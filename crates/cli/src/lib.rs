//! Clap command tree.
//!
//! Every subcommand documents what it controls, the exact topic and payload it
//! uses, and at least one example. `clap_mangen` renders the same text into the
//! generated man pages.

// The parts this package builds on, under the short names used throughout.
use subraumctl_heizung as heizung;
use subraumctl_influx as influx;
use subraumctl_mqtt::{self as mqtt, action};
use subraumctl_music as music;
use subraumctl_pizzamat as pizzamat;
#[cfg(feature = "user")]
use subraumctl_presence as presence;
use subraumctl_smoothiesaur as smoothiesaur;
use subraumctl_soundboard as soundboard;
#[cfg(feature = "strichliste")]
use subraumctl_strichliste as strichliste;
use subraumctl_theme::color;

#[cfg(feature = "config")]
pub mod config;

use std::path::PathBuf;
use std::time::Duration;

use clap::{Args, Parser, Subcommand, ValueEnum};

/// The version of this build, as `--version` prints it.
pub const VERSION: &str = env!("SUBRAUMCTL_VERSION");

use crate::action::{
    AudioRoom, DmxAnimation, DmxGroup, Outlet, RadiationTarget, SmoothieRelay, SobSound,
};
use crate::color::ThemePreset;
use crate::mqtt::DEFAULT_BROKER;
use crate::music::StationId;
use crate::smoothiesaur::DEFAULT_SMOOTHIE_URL;

#[derive(Parser, Debug)]
#[command(
    name = "subraumctl",
    version = VERSION,
    about = "Control the subraum over MQTT and EDI AMQP",
    long_about = "subraumctl controls the subraum lights, outlets, alerts and \
smoothiesaur over MQTT (TCP) and HTTP, heating and Pizzamat food orders over EDI AMQP, \
and room climate and power readings over InfluxDB HTTP. \
It also provides a keyboard-driven ratatui TUI \
with safe mode, automatic reconnects, a live traffic pane and an application log pane.",
    after_help = "Broker: normal MQTT over TCP (tcp:// or ssl://), no WebSockets.\n\
Default: tcp://mqtt.subraum.c3pb.de:1883 (override with --broker or SUBRAUMCTL_BROKER).\n\
\n\
Examples:\n\
  subraumctl dmx subraum.all rainbow\n\
  subraumctl white-light apply --warm 128 --cold 200 --all\n\
  subraumctl tui --view lighting --accent-color teal\n\
  subraumctl tui --theme high-contrast --error-color 'rgb(255,80,80)'\n\
  subraumctl man --output-dir ./man"
)]
pub struct Cli {
    #[command(flatten)]
    pub global: GlobalArgs,

    #[command(subcommand)]
    pub command: CliCommand,
}

const MQTT: &str = "MQTT options";
const GLOBAL: &str = "Global options";
#[cfg(feature = "netdetect")]
const NETWORK: &str = "Network detection options";
#[cfg(feature = "strichliste")]
const STRICHLISTE: &str = "Strichliste options";
const SMOOTHIESAUR: &str = "Smoothiesaur options";
const INFLUX: &str = "InfluxDB options";
const HEIZUNG: &str = "Heizung options";
const SOUNDBOARD: &str = "Soundboard options";
const PIZZAMAT: &str = "Pizzamat options";
#[cfg(feature = "user")]
const PRESENCE: &str = "Presence options";
const MPD: &str = "MPD options";
#[cfg(feature = "self-update")]
const UPDATE: &str = "Update options";
#[cfg(feature = "audio-pulse")]
const AUDIO: &str = "Audio read-back options";

/// Options every command accepts, before or after the command name.
///
/// Service options live on the commands that use them; see [`ServiceArgs`].
#[derive(Args, Clone, Debug)]
pub struct GlobalArgs {
    /// MQTT broker URI (tcp:// or ssl://; WebSockets are not supported)
    #[arg(
        short = 'b',
        long,
        global = true,
        env = "SUBRAUMCTL_BROKER",
        default_value = DEFAULT_BROKER,
        help_heading = MQTT
    )]
    pub broker: String,

    /// MQTT client id (default: subraumctl-<8 hex>)
    #[arg(long, global = true, help_heading = MQTT)]
    pub client_id: Option<String>,

    /// Account for logging in to the MQTT broker, if it asks for one; not
    /// your name in the subraum, which is --user
    #[arg(long, global = true, env = "SUBRAUMCTL_USERNAME", help_heading = MQTT)]
    pub username: Option<String>,

    /// Password of the --username account on the MQTT broker (prefer the
    /// environment variable)
    #[arg(
        long,
        global = true,
        env = "SUBRAUMCTL_PASSWORD",
        hide_env_values = true,
        help_heading = MQTT
    )]
    pub password: Option<String>,

    /// MQTT keep-alive interval in seconds (1..=3600)
    #[arg(
        long,
        global = true,
        env = "SUBRAUMCTL_MQTT_KEEP_ALIVE",
        default_value_t = 60,
        value_parser = clap::value_parser!(u64).range(1..=3600),
        help_heading = MQTT
    )]
    pub keep_alive: u64,

    /// MQTT connect timeout in seconds (1..=120)
    #[arg(
        long,
        global = true,
        env = "SUBRAUMCTL_MQTT_CONNECT_TIMEOUT",
        default_value_t = 5,
        value_parser = clap::value_parser!(u64).range(1..=120),
        help_heading = MQTT
    )]
    pub connect_timeout: u64,

    /// Resume the MQTT session of --client-id instead of starting clean
    #[arg(long, global = true, help_heading = MQTT)]
    pub no_clean_session: bool,

    /// Timeout in seconds for MQTT get/subscribe/status commands (1..=86400)
    #[arg(
        long,
        global = true,
        env = "SUBRAUMCTL_MQTT_WAIT",
        default_value_t = 3,
        value_parser = clap::value_parser!(u64).range(1..=86400),
        help_heading = MQTT
    )]
    pub wait: u64,

    /// Your name in the subraum: who a command comes from, and who logs in,
    /// logs out and announces an ETA (default: subraumctl, which cannot log
    /// in); not the MQTT broker account, which is --username
    #[cfg_attr(
        feature = "user",
        arg(long, global = true, env = "SUBRAUMCTL_USER", value_parser = parse_user, help_heading = GLOBAL)
    )]
    #[cfg_attr(not(feature = "user"), arg(skip))]
    pub user: Option<String>,

    /// HOST:PORT that only answers inside the subraum network; repeatable
    /// [default: fritteuse.subraum.c3pb.de:8086]
    #[cfg_attr(
        feature = "netdetect",
        arg(
            long,
            global = true,
            env = "SUBRAUMCTL_NETWORK_PROBE",
            value_name = "HOST:PORT",
            value_delimiter = ',',
            value_parser = parse_network_probe,
            help_heading = NETWORK
        )
    )]
    #[cfg_attr(not(feature = "netdetect"), arg(skip))]
    pub network_probe: Vec<String>,

    /// WiFi name of the subraum: connected to it means being there (needs
    /// nmcli); repeatable, an empty name switches the check off
    #[cfg_attr(
        feature = "netdetect",
        arg(
            long,
            global = true,
            env = "SUBRAUMCTL_NETWORK_SSID",
            value_name = "NAME",
            default_values = subraumctl_netdetect::DEFAULT_SSIDS,
            help_heading = NETWORK
        )
    )]
    #[cfg_attr(not(feature = "netdetect"), arg(skip))]
    pub network_ssid: Vec<String>,

    /// MAC address of the subraum's router: using it means being there;
    /// repeatable, an empty value switches the check off
    #[cfg_attr(
        feature = "netdetect",
        arg(
            long,
            global = true,
            env = "SUBRAUMCTL_NETWORK_GATEWAY_MAC",
            value_name = "MAC",
            value_delimiter = ',',
            default_value = subraumctl_netdetect::DEFAULT_GATEWAY_MAC,
            value_parser = parse_gateway_mac,
            help_heading = NETWORK
        )
    )]
    #[cfg_attr(not(feature = "netdetect"), arg(skip))]
    pub network_gateway_mac: Vec<String>,

    /// Time for the network check in seconds (1..=120)
    #[cfg_attr(
        feature = "netdetect",
        arg(
            long,
            global = true,
            env = "SUBRAUMCTL_NETWORK_TIMEOUT",
            default_value_t = 1,
            value_parser = clap::value_parser!(u64).range(1..=120),
            help_heading = NETWORK
        )
    )]
    #[cfg_attr(not(feature = "netdetect"), arg(skip))]
    pub network_timeout: u64,

    /// Do not check whether this computer is in the subraum network
    #[cfg_attr(
        feature = "netdetect",
        arg(long, global = true, help_heading = NETWORK)
    )]
    #[cfg_attr(not(feature = "netdetect"), arg(skip))]
    pub no_network_detect: bool,
    /// Read options from this file instead of the default configuration file
    #[cfg_attr(
        feature = "config",
        arg(long, global = true, env = "SUBRAUMCTL_CONFIG", value_name = "PATH", help_heading = GLOBAL)
    )]
    #[cfg_attr(not(feature = "config"), arg(skip))]
    pub config_file: Option<PathBuf>,

    /// Ignore the configuration file
    #[cfg_attr(
        feature = "config",
        arg(long, global = true, env = "SUBRAUMCTL_NO_CONFIG", help_heading = GLOBAL)
    )]
    #[cfg_attr(not(feature = "config"), arg(skip))]
    pub no_config: bool,

    /// Preview wire actions without publishing or sending them
    #[arg(long, global = true, help_heading = GLOBAL)]
    pub dry_run: bool,

    /// Emit one JSON object per line
    #[arg(long, global = true, help_heading = GLOBAL)]
    pub json: bool,

    /// Suppress non-error human output
    #[arg(short = 'q', long, global = true, help_heading = GLOBAL)]
    pub quiet: bool,

    /// Increase log verbosity (-v info, -vv debug, -vvv trace)
    #[arg(short = 'v', long, global = true, action = clap::ArgAction::Count, help_heading = GLOBAL)]
    pub verbose: u8,

    /// Service options of the selected command, filled in by
    /// [`Cli::resolved_global`]; defaults for services the command does not use.
    #[arg(skip)]
    pub services: ServiceArgs,

    /// What the configuration file contributed, filled in by
    /// [`config::parse`].
    #[cfg(feature = "config")]
    #[arg(skip)]
    pub config: config::Context,

    /// `mcp --strichliste-mcp-writes`, filled in by [`Cli::resolved_global`].
    #[cfg(all(feature = "strichliste", feature = "mcp"))]
    #[arg(skip)]
    pub strichliste_mcp_writes: bool,
}

pub use subraumctl_core::DEFAULT_USER;

/// A user name EDI can carry: not blank and without control characters.
/// Unusual characters are allowed; see [`greeting_scripts_accept`].
#[cfg_attr(not(feature = "user"), allow(dead_code))]
fn parse_user(value: &str) -> Result<String, String> {
    if value.trim().is_empty() {
        return Err("the user name must not be empty".into());
    }
    if value.chars().any(char::is_control) {
        return Err("the user name must not contain control characters".into());
    }
    Ok(value.to_owned())
}

/// Empty stays empty: that is how the check is switched off.
#[cfg(feature = "netdetect")]
fn parse_gateway_mac(value: &str) -> Result<String, String> {
    if value.is_empty() {
        return Ok(String::new());
    }
    subraumctl_netdetect::normalize_mac(value)
}

/// Checked here so a typo is a usage error; kept as text because the option
/// exists in builds without network detection too.
#[cfg(feature = "netdetect")]
fn parse_network_probe(value: &str) -> Result<String, String> {
    value
        .parse::<subraumctl_netdetect::Target>()
        .map(|target| target.to_string())
}

/// EDI's greeting scripts only run for names made of ASCII letters, digits,
/// spaces, `.` and `-`. Other names still log in, silently.
pub fn greeting_scripts_accept(user: &str) -> bool {
    !user.is_empty()
        && user
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | '-'))
}

impl GlobalArgs {
    /// The name sent as `user` with every command.
    pub fn user_name(&self) -> &str {
        self.user.as_deref().unwrap_or(DEFAULT_USER)
    }

    /// The configured personal name; presence commands refuse to run without.
    pub fn personal_user(&self) -> Option<&str> {
        self.user.as_deref()
    }
}

impl Cli {
    /// Rules between global options, which clap cannot check itself when the
    /// options are given on different sides of the command name.
    pub fn validate(&self) -> Result<(), clap::Error> {
        if self.global.no_clean_session && self.global.client_id.is_none() {
            // A generated client id never matches a stored session.
            return Err(<Self as clap::CommandFactory>::command().error(
                clap::error::ErrorKind::MissingRequiredArgument,
                "--no-clean-session requires --client-id: a session is resumed by its client id",
            ));
        }
        Ok(())
    }

    /// The global options together with the service options given on the
    /// selected command. Service code reads its settings from this.
    pub fn resolved_global(&self) -> GlobalArgs {
        let mut global = self.global.clone();
        let services = &mut global.services;
        match &self.command {
            #[cfg(feature = "strichliste")]
            CliCommand::Strichliste(args) => services.strichliste = args.options.clone(),
            #[cfg(feature = "mcp")]
            CliCommand::Mcp(args) => {
                *services = args.services.clone();
                #[cfg(feature = "strichliste")]
                {
                    global.strichliste_mcp_writes = args.strichliste_mcp_writes;
                }
            }
            CliCommand::Smoothiesaur(args) => services.smoothiesaur = args.options.clone(),
            CliCommand::Heizung(args) => services.heizung = args.options.clone(),
            CliCommand::Pizzamat(args) => services.pizzamat = args.options.clone(),
            CliCommand::Soundboard(args) => services.soundboard = args.options.clone(),
            #[cfg(feature = "user")]
            CliCommand::Presence(args) => services.presence = args.options.clone(),
            CliCommand::Climate(args) => services.influx = args.options.clone(),
            CliCommand::Power(args) => services.influx = args.options.clone(),
            CliCommand::Music(args) => services.mpd = args.options.clone(),
            #[cfg(feature = "audio-pulse")]
            CliCommand::Audio(args) => services.audio = args.options.clone(),
            CliCommand::Tui(args) => *services = args.services.clone(),
            _ => {}
        }
        global
    }
}

/// Every service's options, as accepted by `tui` and `mcp`.
#[derive(Args, Clone, Debug, Default)]
pub struct ServiceArgs {
    #[cfg(feature = "strichliste")]
    #[command(flatten)]
    pub strichliste: StrichlisteOpts,

    #[command(flatten)]
    pub smoothiesaur: SmoothiesaurOpts,

    #[command(flatten)]
    pub influx: InfluxOpts,

    #[command(flatten)]
    pub heizung: HeizungOpts,

    #[command(flatten)]
    pub soundboard: SoundboardOpts,

    #[command(flatten)]
    pub pizzamat: PizzamatOpts,

    #[cfg(feature = "user")]
    #[command(flatten)]
    pub presence: PresenceOpts,

    #[command(flatten)]
    pub mpd: MpdOpts,

    #[cfg(feature = "audio-pulse")]
    #[command(flatten)]
    pub audio: AudioOpts,
}

// Each group is `global` so it may follow a nested subcommand as well:
// `heizung --heizung-timeout 5 status` and `heizung status --heizung-timeout 5`.

#[cfg(feature = "strichliste")]
#[derive(Args, Clone, Debug)]
pub struct StrichlisteOpts {
    /// Strichliste 0.11.0 API base URL, including /strich-api
    #[arg(
        long,
        global = true,
        env = "SUBRAUMCTL_STRICHLISTE_URL",
        default_value = crate::strichliste::DEFAULT_URL,
        help_heading = STRICHLISTE
    )]
    pub strichliste_url: Option<String>,

    /// Your Strichliste numeric user id
    #[arg(long, global = true, env = "SUBRAUMCTL_STRICHLISTE_USER_ID", help_heading = STRICHLISTE)]
    pub strichliste_user_id: Option<u64>,

    /// Strichliste HTTP timeout in seconds (1..=120)
    #[arg(
        long,
        global = true,
        env = "SUBRAUMCTL_STRICHLISTE_TIMEOUT",
        default_value_t = 5,
        value_parser = clap::value_parser!(u64).range(1..=120),
        help_heading = STRICHLISTE
    )]
    pub strichliste_timeout: u64,
}

#[cfg(feature = "strichliste")]
impl Default for StrichlisteOpts {
    fn default() -> Self {
        Self {
            strichliste_url: Some(crate::strichliste::DEFAULT_URL.into()),
            strichliste_user_id: None,
            strichliste_timeout: 5,
        }
    }
}

#[derive(Args, Clone, Debug)]
pub struct SmoothiesaurOpts {
    /// Smoothiesaur command endpoint
    #[arg(
        long,
        global = true,
        env = "SUBRAUMCTL_SMOOTHIESAUR_URL",
        default_value = DEFAULT_SMOOTHIE_URL,
        help_heading = SMOOTHIESAUR
    )]
    pub smoothiesaur_url: String,
}

impl Default for SmoothiesaurOpts {
    fn default() -> Self {
        Self {
            smoothiesaur_url: DEFAULT_SMOOTHIE_URL.into(),
        }
    }
}

#[derive(Args, Clone, Debug)]
pub struct InfluxOpts {
    /// InfluxDB v1 query endpoint for sensor readings
    #[arg(
        long,
        global = true,
        env = "SUBRAUMCTL_INFLUX_URL",
        default_value = crate::influx::DEFAULT_URL,
        help_heading = INFLUX
    )]
    pub influx_url: String,

    /// InfluxDB HTTP timeout in seconds (1..=120)
    #[arg(
        long,
        global = true,
        env = "SUBRAUMCTL_INFLUX_TIMEOUT",
        default_value_t = 3,
        value_parser = clap::value_parser!(u64).range(1..=120),
        help_heading = INFLUX
    )]
    pub influx_timeout: u64,
}

impl Default for InfluxOpts {
    fn default() -> Self {
        Self {
            influx_url: crate::influx::DEFAULT_URL.into(),
            influx_timeout: 3,
        }
    }
}

#[derive(Args, Clone, Debug)]
pub struct HeizungOpts {
    /// Heating EDI AMQP endpoint (independent of --broker)
    #[arg(
        long,
        global = true,
        env = "SUBRAUMCTL_HEIZUNG_AMQP_URL",
        default_value = crate::heizung::DEFAULT_AMQP_URL,
        help_heading = HEIZUNG
    )]
    pub heizung_amqp_url: String,

    /// Heating connection/reply timeout in seconds (1..=120)
    #[arg(
        long,
        global = true,
        env = "SUBRAUMCTL_HEIZUNG_TIMEOUT",
        default_value_t = 15,
        value_parser = clap::value_parser!(u64).range(1..=120),
        help_heading = HEIZUNG
    )]
    pub heizung_timeout: u64,
}

impl Default for HeizungOpts {
    fn default() -> Self {
        Self {
            heizung_amqp_url: crate::heizung::DEFAULT_AMQP_URL.into(),
            heizung_timeout: 15,
        }
    }
}

#[derive(Args, Clone, Debug)]
pub struct SoundboardOpts {
    /// Soundboard EDI AMQP endpoint (independent of MQTT and other EDI services)
    #[arg(
        long,
        global = true,
        env = "SUBRAUMCTL_SOUNDBOARD_AMQP_URL",
        default_value = crate::soundboard::DEFAULT_AMQP_URL,
        help_heading = SOUNDBOARD
    )]
    pub soundboard_amqp_url: String,

    /// Soundboard request timeout in seconds (1..=120)
    #[arg(
        long,
        global = true,
        env = "SUBRAUMCTL_SOUNDBOARD_TIMEOUT",
        default_value_t = 15,
        value_parser = clap::value_parser!(u64).range(1..=120),
        help_heading = SOUNDBOARD
    )]
    pub soundboard_timeout: u64,
}

impl Default for SoundboardOpts {
    fn default() -> Self {
        Self {
            soundboard_amqp_url: crate::soundboard::DEFAULT_AMQP_URL.into(),
            soundboard_timeout: 15,
        }
    }
}

#[derive(Args, Clone, Debug)]
pub struct PizzamatOpts {
    /// Pizzamat EDI AMQP endpoint
    #[arg(
        long,
        global = true,
        env = "SUBRAUMCTL_PIZZAMAT_AMQP_URL",
        default_value = crate::pizzamat::DEFAULT_AMQP_URL,
        help_heading = PIZZAMAT
    )]
    pub pizzamat_amqp_url: String,

    /// Pizzamat order identity [default: --user]; use the same identity as
    /// your existing bot orders
    #[arg(long, global = true, env = "SUBRAUMCTL_PIZZAMAT_USER", help_heading = PIZZAMAT)]
    pub pizzamat_user: Option<String>,

    /// Use puzza-* commands for a debug-build Pizzamat server
    #[arg(long, global = true, env = "SUBRAUMCTL_PIZZAMAT_DEBUG", help_heading = PIZZAMAT)]
    pub pizzamat_debug: bool,

    /// Pizzamat request timeout in seconds (1..=120; includes order-start announcements)
    #[arg(
        long,
        global = true,
        env = "SUBRAUMCTL_PIZZAMAT_TIMEOUT",
        default_value_t = 15,
        value_parser = clap::value_parser!(u64).range(1..=120),
        help_heading = PIZZAMAT
    )]
    pub pizzamat_timeout: u64,
}

impl Default for PizzamatOpts {
    fn default() -> Self {
        Self {
            pizzamat_amqp_url: crate::pizzamat::DEFAULT_AMQP_URL.into(),
            pizzamat_user: None,
            pizzamat_debug: false,
            pizzamat_timeout: 15,
        }
    }
}

#[cfg(feature = "user")]
#[derive(Args, Clone, Debug)]
pub struct PresenceOpts {
    /// Presence EDI AMQP endpoint (independent of MQTT and other EDI services)
    #[arg(
        long,
        global = true,
        env = "SUBRAUMCTL_PRESENCE_AMQP_URL",
        default_value = crate::presence::DEFAULT_AMQP_URL,
        help_heading = PRESENCE
    )]
    pub presence_amqp_url: String,

    /// Presence request timeout in seconds (1..=120)
    #[arg(
        long,
        global = true,
        env = "SUBRAUMCTL_PRESENCE_TIMEOUT",
        default_value_t = 15,
        value_parser = clap::value_parser!(u64).range(1..=120),
        help_heading = PRESENCE
    )]
    pub presence_timeout: u64,
}

#[cfg(feature = "user")]
impl Default for PresenceOpts {
    fn default() -> Self {
        Self {
            presence_amqp_url: crate::presence::DEFAULT_AMQP_URL.into(),
            presence_timeout: 15,
        }
    }
}

#[derive(Args, Clone, Debug)]
pub struct MpdOpts {
    /// MPD server address (host or host:port; port defaults to 6600)
    #[arg(
        long,
        global = true,
        env = "SUBRAUMCTL_MPD_ADDRESS",
        default_value = crate::music::DEFAULT_ADDRESS,
        help_heading = MPD
    )]
    pub mpd_address: String,

    /// MPD password (prefer the environment variable)
    #[arg(
        long,
        global = true,
        env = "SUBRAUMCTL_MPD_PASSWORD",
        hide_env_values = true,
        help_heading = MPD
    )]
    pub mpd_password: Option<String>,

    /// MPD connection timeout in seconds (1..=120)
    #[arg(
        long,
        global = true,
        env = "SUBRAUMCTL_MPD_TIMEOUT",
        default_value_t = 3,
        value_parser = clap::value_parser!(u64).range(1..=120),
        help_heading = MPD
    )]
    pub mpd_timeout: u64,
}

impl Default for MpdOpts {
    fn default() -> Self {
        Self {
            mpd_address: crate::music::DEFAULT_ADDRESS.into(),
            mpd_password: None,
            mpd_timeout: 3,
        }
    }
}

/// Where the room sound servers are and how pactl is run.
#[cfg(feature = "audio-pulse")]
#[derive(Args, Clone, Debug)]
pub struct AudioOpts {
    /// Sound server of a room or the master, as <ROOM>=<HOST> (repeatable;
    /// an empty host removes the default)
    #[arg(
        long = "audio-host",
        global = true,
        env = "SUBRAUMCTL_AUDIO_HOST",
        value_name = "ROOM=HOST",
        value_delimiter = ',',
        help_heading = AUDIO
    )]
    pub audio_host: Vec<subraumctl_audio::HostOverride>,

    /// pactl program used to talk to the sound servers
    #[arg(
        long,
        global = true,
        env = "SUBRAUMCTL_PACTL",
        value_name = "PATH",
        default_value = subraumctl_audio::DEFAULT_PACTL,
        help_heading = AUDIO
    )]
    pub pactl: PathBuf,

    /// Longest a single pactl call may take, in seconds (1..=60)
    #[arg(
        long,
        global = true,
        env = "SUBRAUMCTL_AUDIO_TIMEOUT",
        default_value_t = 3,
        value_parser = clap::value_parser!(u64).range(1..=60),
        help_heading = AUDIO
    )]
    pub audio_timeout: u64,
}

#[cfg(feature = "audio-pulse")]
impl Default for AudioOpts {
    fn default() -> Self {
        Self {
            audio_host: Vec::new(),
            pactl: subraumctl_audio::DEFAULT_PACTL.into(),
            audio_timeout: 3,
        }
    }
}

#[derive(Subcommand, Debug)]
pub enum CliCommand {
    /// Balance, payments, transfers and purchase rank on Strichliste 0.11.0
    #[cfg(feature = "strichliste")]
    Strichliste(StrichlisteArgs),

    /// Start the MCP server on stdio (only explicitly registered tools are exposed)
    #[cfg(feature = "mcp")]
    Mcp(McpArgs),

    /// Look for a newer release on GitHub and replace this binary with it
    ///
    /// Every commit on master is released, so "newer" means the release
    /// published last. Asks before installing unless --yes is given; without a
    /// terminal and without --yes it only reports.
    #[cfg(feature = "self-update")]
    #[command(
        after_help = "Examples:\n  subraumctl update --check\n  subraumctl update\n  subraumctl update --yes"
    )]
    Update(UpdateArgs),

    /// Send a DMX animation command to edi/cmd/dmx
    ///
    /// Payload: {"args":"<group> <animation>"}
    #[command(
        after_help = "Examples:\n  subraumctl dmx subraum.all rainbow\n  subraumctl dmx hack.floor backgroundb"
    )]
    Dmx(DmxArgs),

    /// Apply warm/cold values to white-light cells
    ///
    /// Publishes `w <warm> c <cold> ` to light/esp/request/<cell> for every
    /// selected cell. Cell status is read from light/esp/status/<cell>.
    #[command(
        after_help = "Examples:\n  subraumctl white-light apply --warm 128 --cold 200 --all\n  subraumctl white-light apply --warm 10 --cold 20 --cell LM3_A020A63498E7\n  subraumctl white-light cells\n  subraumctl white-light status"
    )]
    WhiteLight(WhiteLightArgs),

    /// Switch a simple outlet via edi/cmd/act
    ///
    /// Payload: {"args":"<outlet> on"} or {"args":"<outlet> off"}
    #[command(
        after_help = "Outlets: make.colors, make.bright, ert, stationaere_kuehlungsloesung, compressor, white-power, dodekaeder\n\nExamples:\n  subraumctl outlet make.colors on\n  subraumctl outlet white-power off"
    )]
    Outlet(OutletArgs),

    /// Mute, attach and set the volume of a room's audio via edi/cmd/*
    ///
    /// Payload: {"args":"<room>","user":"<user>"}; volume sends
    /// {"args":"<room> <percent>%","user":"<user>"} to edi/cmd/volume.
    /// <user> is subraumctl unless --user is set.
    #[command(
        after_help = "Topics: edi/cmd/mute, edi/cmd/unmute, edi/cmd/ama (attach), edi/cmd/amd (detach), edi/cmd/volume\n\nExamples:\n  subraumctl audio mute hack\n  subraumctl audio attach cook\n  subraumctl audio volume make 60\n  subraumctl --dry-run audio volume elab 120 --raise-maximum"
    )]
    Audio(AudioArgs),

    /// Radiation emitters, sob sounds and the alert LED condition
    #[command(
        after_help = "Examples:\n  subraumctl alert radiation make\n  subraumctl alert sob noot-noot\n  subraumctl alert status --watch"
    )]
    Alert(AlertArgs),

    /// System commands (telinit)
    #[command(
        after_help = "Examples:\n  subraumctl system telinit on\n  subraumctl system telinit off"
    )]
    System(SystemArgs),

    /// Control the smoothiesaur over its HTTP command endpoint
    ///
    /// Relay and laser commands are plain HTTP POSTs to --smoothiesaur-url.
    /// Status values are read from the smoothie/# MQTT topics.
    #[command(
        name = "smoothiesaur",
        visible_alias = "smoothie",
        after_help = "Examples:\n  subraumctl smoothiesaur relay pump-primary on\n  subraumctl smoothiesaur laser 128\n  subraumctl smoothiesaur zero\n  subraumctl smoothiesaur status --watch"
    )]
    Smoothiesaur(SmoothieArgs),

    /// Read or set per-room heating targets over EDI AMQP
    ///
    /// Publishes to exchange cmd, routing key heizung; replies arrive on msg.
    /// Reads report target temperature and time remaining, not measured temperature.
    #[command(
        after_help = "Examples:\n  subraumctl heizung rooms\n  subraumctl heizung status\n  subraumctl heizung get hack make\n  subraumctl heizung set hack make 21.5 -d 120\n  subraumctl heizung set --all 20\n  subraumctl heizung status hack --watch"
    )]
    Heizung(HeizungArgs),

    /// Shared food orders on the Pizzamat over EDI AMQP
    ///
    /// Publishes pizza-<operation> to exchange cmd and prints the service's
    /// reply. A reply means the command arrived, not that it was accepted:
    /// read it. Nothing is retried.
    #[command(
        visible_alias = "pizza",
        after_help = "Examples:\n  subraumctl pizzamat status\n  subraumctl pizzamat services\n  subraumctl pizzamat --pizzamat-user alice start pizza-place\n  subraumctl pizzamat add Pizza Margherita\n  subraumctl pizzamat commit\n  subraumctl --dry-run pizzamat reset"
    )]
    Pizzamat(PizzamatArgs),

    /// Search and play soundboard samples over EDI AMQP
    ///
    /// Publishes sobfind/sob to exchange cmd. `play` is confirmed by the
    /// broker only; there is no reply that the sample was audible.
    #[command(
        after_help = "Examples:\n  subraumctl soundboard search noot\n  subraumctl soundboard play 'noot noot'\n  subraumctl --json soundboard search airhorn"
    )]
    Soundboard(SoundboardArgs),

    /// Log in and out of the subraum, announce an ETA, list who is there
    ///
    /// Publishes login, logout, ul, eta or uneta to exchange cmd as --user and
    /// prints EDI's reply. EDI announces every login and logout in the room
    /// (speech, chat, per-user scripts). Everything but `list` needs --user.
    #[cfg(feature = "user")]
    #[command(
        after_help = "Examples:\n  subraumctl presence list\n  subraumctl --user alice presence login\n  subraumctl --user alice presence eta 18:30\n  subraumctl --user alice presence uneta\n  subraumctl --user alice presence logout\n  subraumctl --json presence ul"
    )]
    Presence(PresenceArgs),

    /// Read measured room temperature and humidity from InfluxDB
    #[command(
        after_help = "Examples:\n  subraumctl climate status\n  subraumctl --json climate status --mode latest\n  subraumctl climate status --watch --interval 30"
    )]
    Climate(ClimateArgs),

    /// Read meter power for L1, L2, L3 and total in watts from InfluxDB
    #[command(
        after_help = "Examples:\n  subraumctl power status\n  subraumctl --json power status --mode latest\n  subraumctl power status --watch --interval 30"
    )]
    Power(PowerArgs),

    /// Read the current MPD song and control playback or radio stations
    ///
    /// MPD runs on the music host (default audiomaster:6600). Station commands
    /// clear the queue, add the station URI and start playback.
    #[command(
        after_help = "Examples:\n  subraumctl music status\n  subraumctl music play\n  subraumctl music pause\n  subraumctl music next\n  subraumctl music previous\n  subraumctl music stations\n  subraumctl music station groovesalad\n  subraumctl music status --watch --interval 5"
    )]
    Music(MusicArgs),

    /// Connect, print broker information and the alert condition
    Status,

    /// Tell whether this computer is in the subraum network
    ///
    /// Connects to the --network-probe targets (default: the MQTT broker) and
    /// exits with 0 inside, 3 outside and 4 when that cannot be told.
    #[cfg(feature = "netdetect")]
    #[command(
        after_help = "Examples:\n  subraumctl network status\n  subraumctl --json network status\n  subraumctl network status --network-probe heizung.subraum.c3pb.de:5672\n  subraumctl network status --network-gateway-mac 00:0d:b9:3c:b8:91\n  subraumctl network status -q && subraumctl tui"
    )]
    Network(NetworkArgs),

    /// Publish an arbitrary MQTT message
    ///
    /// The payload is taken from the positional argument or from
    /// --payload-file. Use --retain to set the retain flag.
    #[command(
        after_help = "Examples:\n  subraumctl publish edi/cmd/dmx '{\"args\":\"subraum.all rainbow\"}'\n  subraumctl publish edi/cmd/dmx --payload-file payload.json --retain"
    )]
    Publish(PublishArgs),

    /// Subscribe to a topic and print messages
    #[command(
        after_help = "Examples:\n  subraumctl subscribe 'light/esp/status/#' --count 10\n  subraumctl subscribe 'smoothie/#' --count 0 --wait 30"
    )]
    Subscribe(SubscribeArgs),

    /// Monitor decoded status topics
    #[command(
        after_help = "Examples:\n  subraumctl monitor --kind all\n  subraumctl monitor --kind smoothiesaur --duration 30"
    )]
    Monitor(MonitorArgs),

    /// Start the interactive keyboard-driven TUI
    #[command(
        after_help = "Examples:\n  subraumctl tui\n  subraumctl tui --view lighting --accent-color teal\n  subraumctl tui --view heizung\n  subraumctl tui --theme high-contrast --error-color 'rgb(255,80,80)'\n  subraumctl tui --no-safe-mode"
    )]
    Tui(TuiArgs),

    /// Show and edit the configuration file
    ///
    /// The file sets defaults for options: a flag or an environment variable
    /// still wins. Top-level keys are the long option names (`broker`,
    /// `user`, `mpd-address`); the `[tui]` table holds the options of `tui`.
    #[cfg(feature = "config")]
    #[command(
        after_help = "Examples:\n  subraumctl config path\n  subraumctl config show\n  subraumctl config set user joni\n  subraumctl config set tui.view lighting\n  subraumctl config unset tui.view"
    )]
    Config(ConfigArgs),

    /// Generate man pages for subraumctl and its subcommands
    #[command(
        after_help = "Examples:\n  subraumctl man\n  subraumctl man dmx\n  subraumctl man --output-dir ./man"
    )]
    Man(ManArgs),

    /// Generate shell completions
    #[command(
        after_help = "Examples:\n  subraumctl completions bash\n  subraumctl completions zsh"
    )]
    Completions(CompletionsArgs),
}

#[cfg(feature = "netdetect")]
#[derive(Args, Debug)]
pub struct NetworkArgs {
    #[command(subcommand)]
    pub command: NetworkCommand,
}

#[cfg(feature = "netdetect")]
#[derive(Subcommand, Debug)]
pub enum NetworkCommand {
    /// Probe once and print inside, outside or unknown
    #[command(visible_alias = "get")]
    Status,
}

#[cfg(feature = "strichliste")]
#[derive(Args, Debug)]
pub struct StrichlisteArgs {
    #[command(flatten)]
    pub options: StrichlisteOpts,

    #[command(subcommand)]
    pub command: StrichlisteCommand,
}

#[cfg(feature = "strichliste")]
#[derive(Subcommand, Debug)]
pub enum StrichlisteCommand {
    /// Show a page of your transactions (newest first)
    Transactions {
        #[arg(long, default_value_t = 50, value_parser = clap::value_parser!(u32).range(1..=1000))]
        limit: u32,
        #[arg(long, default_value_t = 0)]
        offset: usize,
    },
    /// Show your current balance in euros
    Balance,
    /// Show your rank by weightedCountOfPurchases (highest first, ties share rank)
    Rank,
    /// Pay a positive amount in euros from your balance
    Pay {
        #[arg(value_parser = crate::strichliste::parse_amount)]
        amount: f64,
        #[arg(long, default_value = "")]
        comment: String,
    },
    /// Add a positive amount in euros to your balance
    Add {
        #[arg(value_parser = crate::strichliste::parse_amount)]
        amount: f64,
        #[arg(long, default_value = "")]
        comment: String,
    },
    /// Send euros to another user selected through interactive name search
    Send {
        #[arg(value_parser = crate::strichliste::parse_amount)]
        amount: f64,
        #[arg(long, default_value = "")]
        comment: String,
    },
}

#[cfg(feature = "mcp")]
#[derive(Args, Debug)]
pub struct McpArgs {
    /// TOML tool permissions file (omitting this uses built-in defaults)
    #[arg(long, value_name = "PATH")]
    pub config: Option<PathBuf>,

    /// Allow MCP pay/add tools; also requires strichliste = "w" in MCP config
    #[cfg(feature = "strichliste")]
    #[arg(long, env = "SUBRAUMCTL_STRICHLISTE_MCP_WRITES", help_heading = STRICHLISTE)]
    pub strichliste_mcp_writes: bool,

    #[command(flatten)]
    pub services: ServiceArgs,
}

/// Where releases are looked up, as accepted by `update` and `tui`.
#[cfg(feature = "self-update")]
#[derive(Args, Clone, Debug)]
pub struct UpdateOpts {
    /// GitHub repository whose releases are used
    #[arg(
        long,
        global = true,
        env = "SUBRAUMCTL_UPDATE_REPO",
        value_name = "OWNER/NAME",
        default_value = subraumctl_update::DEFAULT_REPO,
        help_heading = UPDATE
    )]
    pub update_repo: String,

    /// GitHub API base URL; only tests point this elsewhere
    #[arg(
        long,
        global = true,
        env = "SUBRAUMCTL_UPDATE_API_URL",
        value_name = "URL",
        default_value = subraumctl_update::DEFAULT_API_URL,
        hide = true
    )]
    pub update_api_url: String,
}

#[cfg(feature = "self-update")]
#[derive(Args, Debug)]
pub struct UpdateArgs {
    /// Only report whether a newer release exists
    #[arg(long, conflicts_with = "yes")]
    pub check: bool,

    /// Install without asking for confirmation
    #[arg(short = 'y', long)]
    pub yes: bool,

    #[command(flatten)]
    pub source: UpdateOpts,
}

#[cfg(feature = "config")]
#[derive(Args, Debug)]
pub struct ConfigArgs {
    #[command(subcommand)]
    pub command: ConfigCommand,
}

#[cfg(feature = "config")]
#[derive(Subcommand, Debug)]
pub enum ConfigCommand {
    /// Print the path of the configuration file
    Path,

    /// List every option with its effective value and where it comes from
    ///
    /// The source is flag, env, file or default. Passwords are masked.
    #[command(visible_alias = "get")]
    Show,

    /// Set an option in the configuration file
    ///
    /// The value is checked like the flag's value before the file is written.
    Set {
        /// Long option name; `tui.<name>` for an option of `tui`
        key: String,

        /// Value; true or false for a flag
        #[arg(allow_hyphen_values = true)]
        value: String,
    },

    /// Remove an option from the configuration file
    Unset {
        /// Long option name; `tui.<name>` for an option of `tui`
        key: String,
    },
}

#[derive(Args, Debug)]
pub struct DmxArgs {
    /// DMX group (for example subraum.all or hack.floor)
    #[arg(value_enum)]
    pub group: DmxGroup,

    /// Animation to activate
    #[arg(value_enum)]
    pub animation: DmxAnimation,
}

#[derive(Args, Debug)]
pub struct WhiteLightArgs {
    #[command(subcommand)]
    pub command: WhiteLightCommand,
}

#[derive(Subcommand, Debug)]
pub enum WhiteLightCommand {
    /// Apply warm/cold values to the selected cells
    Apply(WhiteLightApplyArgs),

    /// List the known white-light cell ids
    Cells,

    /// Print the last known status of the white-light cells
    #[command(visible_alias = "get")]
    Status(WhiteLightStatusArgs),
}

#[derive(Args, Debug)]
#[command(
    after_help = "Topic: light/esp/request/<cell>\nPayload: w <warm> c <cold>",
    group(clap::ArgGroup::new("selection").required(true).args(["cells", "all"]))
)]
pub struct WhiteLightApplyArgs {
    /// Warm-white value (0..=255)
    #[arg(long, value_parser = clap::value_parser!(u8))]
    pub warm: u8,

    /// Cold-white value (0..=255)
    #[arg(long, value_parser = clap::value_parser!(u8))]
    pub cold: u8,

    /// Cell id; repeat the flag for multiple cells (or use --all)
    #[arg(long = "cell", value_name = "ID")]
    pub cells: Vec<String>,

    /// Select every known cell
    #[arg(long)]
    pub all: bool,
}

#[derive(Args, Debug)]
pub struct WhiteLightStatusArgs {
    /// Keep watching until interrupted
    #[arg(long)]
    pub watch: bool,
}

#[derive(Args, Debug)]
pub struct OutletArgs {
    /// Outlet name
    #[arg(value_enum)]
    pub outlet: Outlet,

    /// Desired state
    #[arg(value_enum)]
    pub state: OnOff,
}

#[derive(Args, Debug)]
pub struct AudioArgs {
    #[cfg(feature = "audio-pulse")]
    #[command(flatten)]
    pub options: AudioOpts,

    #[command(subcommand)]
    pub command: AudioCommand,
}

#[derive(Subcommand, Debug)]
pub enum AudioCommand {
    /// Mute a room (edi/cmd/mute)
    Mute {
        #[arg(value_enum)]
        room: AudioRoom,
    },

    /// Unmute a room (edi/cmd/unmute)
    Unmute {
        #[arg(value_enum)]
        room: AudioRoom,
    },

    /// Attach a room to the audio master (edi/cmd/ama)
    Attach {
        #[arg(value_enum)]
        room: AudioRoom,
    },

    /// Detach a room from the audio master (edi/cmd/amd)
    Detach {
        #[arg(value_enum)]
        room: AudioRoom,
    },

    /// Set a room's volume in percent (edi/cmd/volume)
    Volume {
        #[arg(value_enum)]
        room: AudioRoom,

        /// Volume in percent (0..=100, or up to 200 with --raise-maximum)
        #[arg(value_parser = clap::value_parser!(u8).range(0..=200))]
        percent: u8,

        /// Allow more than 100 percent
        #[arg(long)]
        raise_maximum: bool,
    },

    /// Set the volume of a room's soundboard sink (pactl, not EDI)
    ///
    /// Runs pactl set-sink-volume on notify.<room> of the room's sound
    /// server. EDI's volume command only reaches the music sink.
    #[cfg(feature = "audio-pulse")]
    SoundboardVolume {
        #[arg(value_enum)]
        room: AudioRoom,

        /// Volume in percent (0..=100, or up to 200 with --raise-maximum)
        #[arg(value_parser = clap::value_parser!(u8).range(0..=200))]
        percent: u8,

        /// Allow more than 100 percent
        #[arg(long)]
        raise_maximum: bool,
    },

    /// Read volume, mute and attach state from the room sound servers
    ///
    /// Read-only, through pactl. A host that does not answer is reported for
    /// its room; the other rooms are still read.
    #[cfg(feature = "audio-pulse")]
    #[command(visible_alias = "get")]
    Status {
        /// Only this room; without it every room and the master
        #[arg(value_enum)]
        room: Option<AudioRoom>,
    },

    /// Add a sink to this computer that plays into a room
    ///
    /// Loads module-tunnel-sink into the local sound server. The default
    /// output is not changed: choose the new sink per application. Everything
    /// played to it is audible in the room.
    #[cfg(feature = "audio-pulse")]
    Connect {
        /// hack, make, cook, elab or master (all rooms); add :notify for the
        /// soundboard sink, as in hack:notify
        target: subraumctl_audio::Target,
    },

    /// Remove the sinks added by connect
    #[cfg(feature = "audio-pulse")]
    Disconnect {
        /// The target given to connect
        #[arg(required_unless_present = "all")]
        target: Option<subraumctl_audio::Target>,

        /// Remove every subraumctl tunnel, including those of earlier runs
        #[arg(long, conflicts_with = "target")]
        all: bool,
    },

    /// List the sinks connect has added to this computer
    #[cfg(feature = "audio-pulse")]
    Connections,
}

#[derive(Args, Debug)]
pub struct PizzamatArgs {
    #[command(flatten)]
    pub options: PizzamatOpts,

    #[command(subcommand)]
    pub command: PizzamatCommand,
}

#[derive(Subcommand, Debug)]
pub enum PizzamatCommand {
    /// Show the current orders (pizza-list)
    #[command(visible_alias = "get", alias = "list")]
    Status,

    /// Show the known delivery services (pizza-services)
    Services,

    /// Start an order at a delivery service (pizza-init)
    #[command(alias = "init")]
    Start {
        /// Delivery service name from `pizzamat services`
        service: String,
    },

    /// Join the order, or mark your order as not finished (pizza-join)
    Join,

    /// Add food to your order; `default` adds your usual order (pizza-add)
    Add {
        /// Food, taken literally; several words are joined with spaces
        #[arg(required = true)]
        food: Vec<String>,
    },

    /// Remove all your items containing a case-sensitive substring (pizza-rm)
    #[command(alias = "rm")]
    Remove {
        #[arg(required = true)]
        food: Vec<String>,
    },

    /// Remove your entire order (pizza-clear)
    Clear,

    /// Mark your order as finished (pizza-commit)
    Commit,

    /// End ordering: mark the shared list as ordered (pizza-lock)
    Lock,

    /// Reopen ordering (pizza-unlock)
    Unlock,

    /// Delete everyone's orders and the session (pizza-reset)
    Reset,

    /// Set your usual order at a delivery service (pizza-set-default)
    SetDefault {
        /// Delivery service name (one word)
        service: String,

        #[arg(required = true)]
        food: Vec<String>,
    },

    /// Add or update a delivery service (pizza-service-add)
    ServiceAdd {
        /// Service name
        name: String,

        /// Display name
        #[arg(long, default_value = "-")]
        display_name: String,

        #[arg(long, default_value = "-")]
        description: String,

        #[arg(long, default_value = "-")]
        order_url: String,

        #[arg(long, default_value = "-")]
        menu_url: String,
    },

    /// Delete a delivery service (pizza-service-rm)
    #[command(alias = "service-rm")]
    ServiceRemove {
        /// Service name
        service: String,
    },
}

#[derive(Args, Debug)]
pub struct SoundboardArgs {
    #[command(flatten)]
    pub options: SoundboardOpts,

    #[command(subcommand)]
    pub command: SoundboardCommand,
}

#[derive(Subcommand, Debug)]
pub enum SoundboardCommand {
    /// List the samples matching a search text (sobfind)
    #[command(alias = "find")]
    Search {
        /// Search text, sent literally
        query: String,
    },

    /// Play one sample by its exact name (sob)
    Play {
        /// Sample name from `soundboard search`; quote names with spaces
        sample: String,
    },
}

#[cfg(feature = "user")]
#[derive(Args, Debug)]
pub struct PresenceArgs {
    #[command(flatten)]
    pub options: PresenceOpts,

    #[command(subcommand)]
    pub command: PresenceCommand,
}

#[cfg(feature = "user")]
#[derive(Subcommand, Debug)]
pub enum PresenceCommand {
    /// Log in as --user; EDI greets you audibly in the room (login)
    Login,

    /// Log out --user; EDI announces it in the room (logout)
    Logout,

    /// List who is logged in and who announced an ETA (ul)
    #[command(visible_alias = "ul")]
    List,

    /// Announce when --user will arrive (eta)
    Eta {
        /// Time of day: HHMM, HH:MM, HH:MM:SS or HHMMSS
        time: String,
    },

    /// Withdraw the ETA of --user (uneta)
    Uneta,
}

#[derive(Args, Debug)]
pub struct AlertArgs {
    #[command(subcommand)]
    pub command: AlertCommand,
}

#[derive(Subcommand, Debug)]
pub enum AlertCommand {
    /// Trigger an electromagnetic radiation emitter
    Radiation {
        /// Which emitter to trigger
        #[arg(value_enum)]
        target: RadiationTarget,
    },

    /// Trigger a sob sound on edi.cmd.sob
    Sob {
        /// Which sound to play
        #[arg(value_enum)]
        sound: SobSound,
    },

    /// Print or watch the alert LED condition (heimdallr/alert/condition)
    #[command(visible_alias = "get", alias = "led")]
    Status {
        /// Keep watching until interrupted
        #[arg(long)]
        watch: bool,
    },
}

#[derive(Args, Debug)]
pub struct SystemArgs {
    #[command(subcommand)]
    pub command: SystemCommand,
}

#[derive(Subcommand, Debug)]
pub enum SystemCommand {
    /// Send a telinit command (on -> 4, off -> 0)
    Telinit {
        /// Desired state
        #[arg(value_enum)]
        state: OnOff,
    },
}

#[derive(Args, Debug)]
pub struct SmoothieArgs {
    #[command(flatten)]
    pub options: SmoothiesaurOpts,

    #[command(subcommand)]
    pub command: SmoothieCommand,
}

#[derive(Subcommand, Debug)]
pub enum SmoothieCommand {
    /// Switch a smoothiesaur relay
    Relay {
        /// Relay name
        #[arg(value_enum)]
        relay: SmoothieRelay,

        /// Desired state
        #[arg(value_enum)]
        state: OnOff,
    },

    /// Set the laser power (0..=255)
    Laser {
        /// Laser power
        #[arg(value_parser = clap::value_parser!(u8))]
        power: u8,
    },

    /// Set the laser power to zero
    Zero,

    /// Print or watch smoothie/# status topics
    #[command(visible_alias = "get")]
    Status {
        /// Keep watching until interrupted
        #[arg(long)]
        watch: bool,
    },
}

#[derive(Args, Debug)]
pub struct ClimateArgs {
    #[command(flatten)]
    pub options: InfluxOpts,

    #[command(subcommand)]
    pub command: ClimateCommand,
}

#[derive(Args, Debug)]
pub struct PowerArgs {
    #[command(flatten)]
    pub options: InfluxOpts,

    #[command(subcommand)]
    pub command: PowerCommand,
}

#[derive(Subcommand, Debug)]
pub enum PowerCommand {
    /// Read phase and total power (15-minute averages by default)
    #[command(visible_alias = "get")]
    Status {
        #[arg(long, value_enum, default_value_t = crate::influx::Mode::Average)]
        mode: crate::influx::Mode,
        #[arg(long)]
        watch: bool,
        /// Seconds between completed reads
        #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u64).range(1..=3600))]
        interval: u64,
    },
}

#[derive(Args, Debug)]
pub struct MusicArgs {
    #[command(flatten)]
    pub options: MpdOpts,

    #[command(subcommand)]
    pub command: MusicCommand,
}

#[derive(Subcommand, Debug)]
pub enum MusicCommand {
    /// Read the MPD playback state and current title
    #[command(visible_alias = "get")]
    Status {
        /// Poll until interrupted
        #[arg(long)]
        watch: bool,

        /// Seconds between completed reads
        #[arg(long, default_value_t = 5, value_parser = clap::value_parser!(u64).range(1..=3600))]
        interval: u64,
    },

    /// Start or resume playback
    Play,

    /// Pause playback
    Pause,

    /// Play the next queue entry
    Next,

    /// Play the previous queue entry
    #[command(alias = "prev")]
    Previous,

    /// List the known radio stations
    Stations,

    /// Replace the queue with a radio station and play it
    #[command(alias = "play-station")]
    Station {
        /// Station id from `music stations`
        #[arg(value_enum)]
        station: StationId,
    },
}

#[derive(Subcommand, Debug)]
pub enum ClimateCommand {
    /// Read all reported locations (15-minute averages by default)
    #[command(visible_alias = "get")]
    Status {
        #[arg(long, value_enum, default_value_t = crate::influx::Mode::Average)]
        mode: crate::influx::Mode,
        #[arg(long)]
        watch: bool,
        /// Seconds between completed reads
        #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u64).range(1..=3600))]
        interval: u64,
    },
}

#[derive(Args, Debug)]
pub struct HeizungArgs {
    #[command(flatten)]
    pub options: HeizungOpts,

    #[command(subcommand)]
    pub command: HeizungCommand,
}

#[derive(Subcommand, Debug)]
pub enum HeizungCommand {
    /// List the six known rooms without connecting
    Rooms,

    /// Read targets and remaining times (all rooms when omitted)
    #[command(visible_alias = "get")]
    Status {
        #[arg(value_enum)]
        rooms: Vec<crate::heizung::Room>,

        /// Poll until interrupted
        #[arg(long)]
        watch: bool,

        /// Seconds between completed reads when watching
        #[arg(long, default_value_t = 5, requires = "watch", value_parser = clap::value_parser!(u64).range(1..=3600))]
        interval: u64,
    },

    /// Set targets for selected rooms; firmware returns to standby after duration
    ///
    /// Wire arguments: set <rooms...> <temperature> -d <minutes>.
    /// Temperature: 15..=25 Celsius in 0.1-degree steps. Duration 0 resets the timer.
    #[command(allow_missing_positional = true)]
    Set {
        #[arg(value_enum, required_unless_present = "all", conflicts_with = "all")]
        rooms: Vec<crate::heizung::Room>,

        /// Target temperature in Celsius
        temperature: f64,

        /// Explicitly select every known room
        #[arg(long)]
        all: bool,

        /// Duration in minutes (0..=35791; service default 180)
        #[arg(short = 'd', long, default_value_t = crate::heizung::DEFAULT_DURATION, value_parser = clap::value_parser!(u32).range(0..=crate::heizung::MAX_DURATION as i64))]
        duration: u32,
    },
}

#[derive(Args, Debug)]
pub struct PublishArgs {
    /// MQTT topic
    pub topic: String,

    /// MQTT payload (required unless --payload-file is used)
    #[arg(required_unless_present = "payload_file")]
    pub payload: Option<String>,

    /// Read the payload from a file
    #[arg(long, value_name = "PATH", conflicts_with = "payload")]
    pub payload_file: Option<PathBuf>,

    /// Set the retain flag
    #[arg(long)]
    pub retain: bool,
}

#[derive(Args, Debug)]
pub struct SubscribeArgs {
    /// MQTT topic filter
    pub topic: String,

    /// Number of messages to print; 0 means until the timeout/interrupt
    #[arg(long, default_value_t = 1)]
    pub count: usize,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
pub enum MonitorKind {
    #[value(name = "alert")]
    Alert,
    #[value(name = "white-light", alias = "white_light")]
    WhiteLight,
    #[value(name = "smoothiesaur", alias = "smoothie")]
    Smoothie,
    #[value(name = "all")]
    All,
}

#[derive(Args, Debug)]
pub struct MonitorArgs {
    /// Which group of status topics to decode
    #[arg(long, value_enum, default_value = "all")]
    pub kind: MonitorKind,

    /// Seconds to stream before exiting; 0 or omitted means until interrupted
    #[arg(long, value_name = "SECS")]
    pub duration: Option<u64>,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
pub enum TuiView {
    #[value(name = "overview")]
    Overview,
    #[value(name = "lighting")]
    Lighting,
    #[value(name = "white-light", alias = "white_light")]
    WhiteLight,
    #[value(name = "outlets")]
    Outlets,
    #[value(name = "alerts")]
    Alerts,
    #[value(name = "system")]
    System,
    #[value(name = "smoothiesaur", alias = "smoothie")]
    Smoothie,
    #[value(name = "audio")]
    Audio,
    #[value(name = "theme")]
    Theme,
    #[value(name = "pizzamat", alias = "pizza")]
    Pizzamat,
    #[value(name = "heizung")]
    Heizung,
    /// Measured room temperature and humidity
    Climate,
    /// Meter power consumption by phase and total
    Power,
    /// MPD playback and radio stations
    Music,
    /// Search and play soundboard samples over EDI AMQP
    Soundboard,
    /// Who is logged in, ETAs, login and logout over EDI AMQP
    #[cfg(feature = "user")]
    Presence,
    /// Strichliste balance, purchase rank, payments and transfers
    #[cfg(feature = "strichliste")]
    Strichliste,
    /// Options, their sources and the configuration file
    #[cfg(feature = "config")]
    Settings,
}

#[derive(Args, Debug)]
#[command(
    after_help = "Colors accept CSS names (teal, orange, rebeccapurple), #rgb/#rrggbb, \
rgb(...), hsl(...) and bare r,g,b or hex values. Alpha is ignored."
)]
pub struct TuiArgs {
    #[command(flatten)]
    pub services: ServiceArgs,

    /// Climate/power history window in minutes (1..=43200); +/- adjusts in the TUI
    #[arg(long, env = "SUBRAUMCTL_GRAPH_MINUTES", default_value_t = 60, value_parser = clap::value_parser!(u64).range(1..=43200))]
    pub graph_minutes: u64,

    /// Initial climate/power presentation; g cycles table, overlay and separate charts
    #[arg(
        long,
        value_enum,
        env = "SUBRAUMCTL_GRAPH_LAYOUT",
        default_value = "table"
    )]
    pub graph_layout: GraphLayout,

    /// Section to open first
    #[arg(long, value_enum, default_value = "overview")]
    pub view: TuiView,

    /// Start disconnected instead of connecting automatically
    #[arg(long)]
    pub no_connect: bool,

    /// Start with safe mode disabled (commands send without confirmation)
    #[arg(long)]
    pub no_safe_mode: bool,

    /// Log --user in when the TUI starts; EDI greets you audibly in the room
    #[cfg(feature = "user")]
    #[arg(long, env = "SUBRAUMCTL_AUTO_LOGIN")]
    pub auto_login: bool,

    /// Log --user out when the TUI exits, if this TUI logged them in;
    /// EDI announces the logout in the room
    #[cfg(feature = "user")]
    #[arg(long, env = "SUBRAUMCTL_AUTO_LOGOUT")]
    pub auto_logout: bool,

    /// Theme preset [default: the saved theme's preset, else dark]
    ///
    /// `s` on the Theme tab saves the theme to
    /// `$XDG_CONFIG_HOME/subraumctl/theme.toml`. Saved colors apply on top of
    /// the preset they were saved for; the color flags below override them.
    #[arg(long, value_enum)]
    pub theme: Option<ThemePreset>,

    /// Background color
    #[arg(long, value_name = "COLOR")]
    pub background_color: Option<String>,

    /// Foreground color
    #[arg(long, value_name = "COLOR")]
    pub foreground_color: Option<String>,

    /// Accent color
    #[arg(long, value_name = "COLOR")]
    pub accent_color: Option<String>,

    /// Selection background color
    #[arg(long, value_name = "COLOR")]
    pub selection_color: Option<String>,

    /// Success color
    #[arg(long, value_name = "COLOR")]
    pub success_color: Option<String>,

    /// Warning color
    #[arg(long, value_name = "COLOR")]
    pub warning_color: Option<String>,

    /// Error color
    #[arg(long, value_name = "COLOR")]
    pub error_color: Option<String>,

    /// Muted color
    #[arg(long, value_name = "COLOR")]
    pub muted_color: Option<String>,

    /// Border color
    #[arg(long, value_name = "COLOR")]
    pub border_color: Option<String>,

    /// Alert LED color
    #[arg(long, value_name = "COLOR")]
    pub alert_color: Option<String>,

    /// Look for a newer release on GitHub when the TUI starts, at most once a day
    #[cfg(feature = "self-update")]
    #[arg(long, env = "SUBRAUMCTL_UPDATE_CHECK", help_heading = UPDATE)]
    pub update_check: bool,

    #[cfg(feature = "self-update")]
    #[command(flatten)]
    pub update: UpdateOpts,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum GraphLayout {
    #[default]
    Table,
    Overlay,
    Separate,
}

#[derive(Args, Debug)]
pub struct ManArgs {
    /// Directory to write .1 files into (default: print the selected page)
    #[arg(long, value_name = "DIR")]
    pub output_dir: Option<PathBuf>,

    /// Subcommand name to render (default: the root page)
    #[arg(value_name = "NAME")]
    pub name: Option<String>,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
pub enum CompletionShell {
    #[value(name = "bash")]
    Bash,
    #[value(name = "zsh")]
    Zsh,
    #[value(name = "fish")]
    Fish,
    #[value(name = "powershell")]
    PowerShell,
    #[value(name = "elvish")]
    Elvish,
}

impl CompletionShell {
    pub fn into_shell(self) -> clap_complete::Shell {
        match self {
            Self::Bash => clap_complete::Shell::Bash,
            Self::Zsh => clap_complete::Shell::Zsh,
            Self::Fish => clap_complete::Shell::Fish,
            Self::PowerShell => clap_complete::Shell::PowerShell,
            Self::Elvish => clap_complete::Shell::Elvish,
        }
    }
}

#[derive(Args, Debug)]
pub struct CompletionsArgs {
    /// Shell to generate completions for
    #[arg(value_enum)]
    pub shell: CompletionShell,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
pub enum OnOff {
    #[value(name = "on")]
    On,
    #[value(name = "off")]
    Off,
}

impl OnOff {
    pub fn is_on(self) -> bool {
        matches!(self, Self::On)
    }
}

impl From<&GlobalArgs> for crate::heizung::Options {
    fn from(global: &GlobalArgs) -> Self {
        Self {
            amqp_url: global.services.heizung.heizung_amqp_url.clone(),
            user: global.user_name().to_owned(),
            timeout: Duration::from_secs(global.services.heizung.heizung_timeout),
        }
    }
}

impl From<&GlobalArgs> for crate::music::Options {
    fn from(global: &GlobalArgs) -> Self {
        Self {
            address: global.services.mpd.mpd_address.clone(),
            password: global.services.mpd.mpd_password.clone(),
            timeout: Duration::from_secs(global.services.mpd.mpd_timeout),
        }
    }
}

#[cfg(feature = "audio-pulse")]
impl From<&GlobalArgs> for subraumctl_audio::Options {
    fn from(global: &GlobalArgs) -> Self {
        let audio = &global.services.audio;
        Self {
            pactl: audio.pactl.clone(),
            hosts: subraumctl_audio::Hosts::with_overrides(&audio.audio_host),
            timeout: Duration::from_secs(audio.audio_timeout),
        }
    }
}

impl From<&GlobalArgs> for crate::pizzamat::Options {
    fn from(global: &GlobalArgs) -> Self {
        Self {
            amqp_url: global.services.pizzamat.pizzamat_amqp_url.clone(),
            // Orders belong to a person: without --pizzamat-user they are
            // placed under the personal name, never under the default one.
            user: global
                .services
                .pizzamat
                .pizzamat_user
                .as_deref()
                .or(global.personal_user())
                .unwrap_or_default()
                .to_owned(),
            debug: global.services.pizzamat.pizzamat_debug,
            timeout: Duration::from_secs(global.services.pizzamat.pizzamat_timeout),
        }
    }
}

impl From<&GlobalArgs> for crate::influx::Options {
    fn from(global: &GlobalArgs) -> Self {
        Self {
            url: global.services.influx.influx_url.clone(),
            timeout: Duration::from_secs(global.services.influx.influx_timeout),
        }
    }
}

#[cfg(feature = "netdetect")]
impl From<&GlobalArgs> for subraumctl_netdetect::Options {
    fn from(global: &GlobalArgs) -> Self {
        use subraumctl_netdetect::Target;

        let given = |values: &[String]| -> Vec<String> {
            values
                .iter()
                .filter(|value| !value.is_empty())
                .cloned()
                .collect()
        };
        // Given probes replace the default, they are not added to it.
        let default = [subraumctl_netdetect::DEFAULT_PROBE.to_owned()];
        let probes = match global.network_probe.as_slice() {
            [] => &default[..],
            given => given,
        };
        let targets: Vec<Target> = probes
            .iter()
            .filter_map(|probe| probe.parse().ok())
            .collect();
        Self {
            enabled: !global.no_network_detect,
            targets,
            timeout: Duration::from_secs(global.network_timeout),
            ssids: given(&global.network_ssid),
            gateway_macs: given(&global.network_gateway_mac),
            nudge_gateway: true,
            ..Self::disabled()
        }
    }
}

#[cfg(feature = "user")]
impl From<&GlobalArgs> for crate::presence::Options {
    fn from(global: &GlobalArgs) -> Self {
        Self {
            amqp_url: global.services.presence.presence_amqp_url.clone(),
            timeout: Duration::from_secs(global.services.presence.presence_timeout),
        }
    }
}

#[cfg(feature = "strichliste")]
impl From<&GlobalArgs> for crate::strichliste::Options {
    fn from(global: &GlobalArgs) -> Self {
        Self {
            url: global.services.strichliste.strichliste_url.clone(),
            user_id: global.services.strichliste.strichliste_user_id,
            timeout: Duration::from_secs(global.services.strichliste.strichliste_timeout),
        }
    }
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "self-update")]
    #[test]
    fn update_checks_are_opt_in_and_the_repository_is_configurable() {
        let cli = Cli::try_parse_from(["subraumctl", "tui"]).unwrap();
        let CliCommand::Tui(args) = cli.command else {
            panic!("tui");
        };
        assert!(!args.update_check);
        assert_eq!(args.update.update_repo, subraumctl_update::DEFAULT_REPO);
        assert_eq!(
            args.update.update_api_url,
            subraumctl_update::DEFAULT_API_URL
        );

        let cli = Cli::try_parse_from(["subraumctl", "tui", "--update-check"]).unwrap();
        assert!(matches!(cli.command, CliCommand::Tui(args) if args.update_check));

        let cli =
            Cli::try_parse_from(["subraumctl", "update", "--yes", "--update-repo", "me/fork"])
                .unwrap();
        let CliCommand::Update(args) = cli.command else {
            panic!("update");
        };
        assert!(args.yes && !args.check);
        assert_eq!(args.source.update_repo, "me/fork");
        assert!(Cli::try_parse_from(["subraumctl", "update", "--check", "--yes"]).is_err());
    }

    use super::*;
    use clap::{CommandFactory, Parser};

    #[test]
    fn command_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn strichliste_is_feature_gated() {
        let result = Cli::try_parse_from(["subraumctl", "strichliste", "balance"]);
        assert_eq!(result.is_ok(), cfg!(feature = "strichliste"));
        let history = Cli::try_parse_from(["subraumctl", "strichliste", "transactions"]);
        assert_eq!(history.is_ok(), cfg!(feature = "strichliste"));
        let view = Cli::try_parse_from(["subraumctl", "tui", "--view", "strichliste"]);
        assert_eq!(view.is_ok(), cfg!(feature = "strichliste"));
        #[cfg(not(feature = "strichliste"))]
        assert!(Cli::try_parse_from(["subraumctl", "tui", "--strichliste-user-id", "27"]).is_err());
    }

    #[cfg(feature = "strichliste")]
    #[test]
    fn strichliste_requires_positive_amounts_and_numeric_account_options() {
        for amount in ["0", "-1", "NaN", "inf", "1e309", "pi"] {
            assert!(Cli::try_parse_from(["subraumctl", "strichliste", "pay", amount]).is_err());
        }
        let cli = Cli::try_parse_from([
            "subraumctl",
            "strichliste",
            "pay",
            "0.001",
            "--strichliste-user-id",
            "27",
        ])
        .unwrap();
        let global = cli.resolved_global();
        assert_eq!(global.services.strichliste.strichliste_user_id, Some(27));
        assert!(
            Cli::try_parse_from([
                "subraumctl",
                "strichliste",
                "--strichliste-user",
                "Me",
                "--strichliste-user-id",
                "27",
                "balance",
            ])
            .is_err()
        );
    }

    #[test]
    fn soundboard_view_and_independent_connection_flags() {
        let cli = Cli::try_parse_from(["subraumctl", "tui", "--view", "soundboard"]).unwrap();
        assert!(matches!(
            cli.command,
            CliCommand::Tui(TuiArgs {
                view: TuiView::Soundboard,
                ..
            })
        ));
        let soundboard = cli.resolved_global().services.soundboard;
        assert_eq!(
            soundboard.soundboard_amqp_url,
            crate::soundboard::Options::default().amqp_url
        );
        assert_eq!(
            soundboard.soundboard_timeout,
            crate::soundboard::Options::default().timeout.as_secs()
        );
        for timeout in ["0", "121"] {
            assert!(
                Cli::try_parse_from(["subraumctl", "tui", "--soundboard-timeout", timeout])
                    .is_err()
            );
        }
        for timeout in ["1", "120"] {
            let cli = Cli::try_parse_from([
                "subraumctl",
                "tui",
                "--soundboard-amqp-url",
                "amqp://soundboard",
                "--soundboard-timeout",
                timeout,
            ])
            .unwrap();
            let services = cli.resolved_global().services;
            let soundboard = services.soundboard.soundboard_amqp_url;
            assert_eq!(soundboard, "amqp://soundboard");
            assert_ne!(soundboard, services.pizzamat.pizzamat_amqp_url);
            assert_ne!(soundboard, services.heizung.heizung_amqp_url);
        }
    }

    #[test]
    fn presence_is_part_of_the_user_feature() {
        let list = Cli::try_parse_from(["subraumctl", "presence", "ul"]);
        let tui = Cli::try_parse_from(["subraumctl", "tui", "--auto-login", "--auto-logout"]);
        #[cfg(not(feature = "user"))]
        assert!(list.is_err() && tui.is_err());
        #[cfg(feature = "user")]
        {
            assert!(matches!(
                list.unwrap().command,
                CliCommand::Presence(PresenceArgs {
                    command: PresenceCommand::List,
                    ..
                })
            ));
            assert!(matches!(
                tui.unwrap().command,
                CliCommand::Tui(TuiArgs {
                    auto_login: true,
                    auto_logout: true,
                    ..
                })
            ));
            // Both are off unless asked for, and the name is never changed.
            let cli = Cli::try_parse_from([
                "subraumctl",
                "--user",
                " Alice B. ",
                "presence",
                "eta",
                "18:30",
                "--presence-timeout",
                "7",
            ])
            .unwrap();
            let global = cli.resolved_global();
            assert_eq!(global.personal_user(), Some(" Alice B. "));
            assert_eq!(global.services.presence.presence_timeout, 7);
            assert!(
                Cli::try_parse_from(["subraumctl", "--presence-timeout", "7", "status"]).is_err()
            );
        }
    }

    #[test]
    fn service_options_belong_to_their_commands() {
        // Accepted on the service command and after its subcommands, but not globally.
        for args in [
            vec!["heizung", "--heizung-timeout", "7", "status"],
            vec!["heizung", "status", "--heizung-timeout", "7"],
        ] {
            let cli = Cli::try_parse_from(["subraumctl"].into_iter().chain(args)).unwrap();
            assert_eq!(cli.resolved_global().services.heizung.heizung_timeout, 7);
        }
        assert!(Cli::try_parse_from(["subraumctl", "--heizung-timeout", "7", "status"]).is_err());
        let mut command = Cli::command();
        command.build();
        let help = command
            .find_subcommand_mut("dmx")
            .unwrap()
            .render_long_help()
            .to_string();
        assert!(
            help.contains("--broker") && !help.contains("--heizung"),
            "{help}"
        );

        // Without flags or environment, parsed values equal the built-in defaults.
        let tui = Cli::try_parse_from(["subraumctl", "tui"]).unwrap();
        assert_eq!(
            format!("{:?}", tui.resolved_global().services),
            format!("{:?}", ServiceArgs::default())
        );
    }

    #[test]
    fn heating_room_selection_and_duration() {
        let cli = Cli::try_parse_from([
            "subraumctl",
            "heizung",
            "set",
            "hack",
            "make",
            "21.5",
            "-d",
            "120",
        ])
        .unwrap();
        match cli.command {
            CliCommand::Heizung(HeizungArgs {
                command:
                    HeizungCommand::Set {
                        rooms,
                        temperature,
                        duration,
                        all,
                    },
                ..
            }) => {
                assert_eq!(
                    rooms,
                    vec![crate::heizung::Room::Hack, crate::heizung::Room::Make]
                );
                assert_eq!(temperature, 21.5);
                assert_eq!(duration, 120);
                assert!(!all);
            }
            other => panic!("unexpected command: {other:?}"),
        }
        for args in [
            vec!["set", "--all", "20"],
            vec!["get", "hack"],
            vec!["status"],
            vec!["status", "make", "--watch", "--interval", "1"],
        ] {
            assert!(Cli::try_parse_from(["subraumctl", "heizung"].into_iter().chain(args)).is_ok());
        }
        for args in [
            vec!["set", "20"],
            vec!["set", "hack", "--all", "20"],
            vec!["get", "unknown"],
            vec!["set", "make", "20", "-d", "35792"],
            vec!["status", "--watch", "--interval", "0"],
        ] {
            assert!(
                Cli::try_parse_from(["subraumctl", "heizung"].into_iter().chain(args)).is_err()
            );
        }
    }

    #[test]
    fn network_detection_is_feature_gated() {
        let status = Cli::try_parse_from(["subraumctl", "network", "status"]);
        assert_eq!(status.is_ok(), cfg!(feature = "netdetect"));
        let option = Cli::try_parse_from(["subraumctl", "--no-network-detect", "status"]);
        assert_eq!(option.is_ok(), cfg!(feature = "netdetect"));
    }

    #[cfg(feature = "netdetect")]
    #[test]
    fn network_options_become_probe_targets() {
        use subraumctl_netdetect::Options;

        let options = |arguments: &[&str]| {
            let cli =
                Cli::try_parse_from([&["subraumctl", "network", "status"], arguments].concat())
                    .unwrap();
            Options::from(&cli.resolved_global())
        };
        let targets = |options: &Options| {
            let targets = options.targets.iter().map(ToString::to_string);
            targets.collect::<Vec<_>>().join(" ")
        };

        // The broker may be a public one, so it is never the target.
        let default = options(&["--broker", "ssl://broker.example"]);
        assert!(default.enabled && default.nudge_gateway);
        assert_eq!(default.ssids, ["subraum", "subraum-legacy"]);
        assert_eq!(default.gateway_macs, ["00:0d:b9:3c:b8:91"]);
        assert_eq!(targets(&default), "fritteuse.subraum.c3pb.de:8086");
        assert_eq!(default.timeout, Duration::from_secs(1));

        // Given probes replace the default; commas separate as in the variable.
        let given = options(&[
            "--network-probe",
            "a:1,b:2",
            "--network-probe",
            "[::1]:3",
            "--network-ssid",
            "subraum",
            "--network-ssid",
            "sub, raum",
            "--network-gateway-mac",
            "AA-BB-CC-00-11-22,02:00:00:00:00:01",
            "--network-timeout",
            "2",
        ]);
        assert_eq!(targets(&given), "a:1 b:2 [::1]:3");
        assert_eq!(given.ssids, ["subraum", "sub, raum"]);
        assert_eq!(
            given.gateway_macs,
            ["aa:bb:cc:00:11:22", "02:00:00:00:00:01"]
        );
        // An empty value switches a check off.
        let off = options(&["--network-ssid", "", "--network-gateway-mac", ""]);
        assert!(off.ssids.is_empty() && off.gateway_macs.is_empty());
        let arguments = ["subraumctl", "--network-gateway-mac", "nope", "status"];
        assert!(Cli::try_parse_from(arguments).is_err());
        assert_eq!(given.timeout, Duration::from_secs(2));

        assert!(!options(&["--no-network-detect"]).enabled);
        for invalid in ["host", "host:0", "host:port"] {
            let arguments = [
                "subraumctl",
                "network",
                "status",
                "--network-probe",
                invalid,
            ];
            assert!(Cli::try_parse_from(arguments).is_err(), "{invalid}");
        }
    }

    #[test]
    fn mcp_requires_the_build_feature_and_explicit_subcommand() {
        let result = Cli::try_parse_from(["subraumctl", "mcp", "--config", "permissions.toml"]);
        #[cfg(feature = "mcp")]
        assert!(matches!(result.unwrap().command, CliCommand::Mcp(_)));
        #[cfg(not(feature = "mcp"))]
        assert!(result.is_err());
        assert!(Cli::try_parse_from(["subraumctl"]).is_err());
        assert!(matches!(
            Cli::try_parse_from(["subraumctl", "status"])
                .unwrap()
                .command,
            CliCommand::Status
        ));
    }

    #[test]
    fn parses_a_dmx_command() {
        let cli = Cli::try_parse_from(["subraumctl", "dmx", "subraum.all", "rainbow"]).unwrap();
        match cli.command {
            CliCommand::Dmx(args) => {
                assert_eq!(args.group, DmxGroup::SubraumAll);
                assert_eq!(args.animation, DmxAnimation::Rainbow);
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn parses_dodekaeder_outlet() {
        let cli = Cli::try_parse_from(["subraumctl", "outlet", "dodekaeder", "on"]).unwrap();
        match cli.command {
            CliCommand::Outlet(args) => {
                assert_eq!(args.outlet, Outlet::Dodekaeder);
                assert!(args.state.is_on());
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn parses_white_light_with_cells() {
        let cli = Cli::try_parse_from([
            "subraumctl",
            "white-light",
            "apply",
            "--warm",
            "1",
            "--cold",
            "2",
            "--cell",
            "LM3_A020A63498E7",
        ])
        .unwrap();
        match cli.command {
            CliCommand::WhiteLight(args) => match args.command {
                WhiteLightCommand::Apply(apply) => {
                    assert_eq!(apply.warm, 1);
                    assert_eq!(apply.cold, 2);
                    assert_eq!(apply.cells, vec!["LM3_A020A63498E7".to_string()]);
                }
                other => panic!("unexpected white-light command: {other:?}"),
            },
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn parses_music_commands_and_station_ids() {
        let cli = Cli::try_parse_from(["subraumctl", "music", "station", "groovesalad"]).unwrap();
        match cli.command {
            CliCommand::Music(MusicArgs {
                command: MusicCommand::Station { station },
                ..
            }) => assert_eq!(station.id(), "groovesalad"),
            other => panic!("unexpected command: {other:?}"),
        }
        assert!(Cli::try_parse_from(["subraumctl", "music", "prev"]).is_ok());
        assert!(Cli::try_parse_from(["subraumctl", "music", "station", "no-such"]).is_err());
        for command in ["status", "play", "pause", "next", "previous", "stations"] {
            assert!(
                Cli::try_parse_from(["subraumctl", "music", command]).is_ok(),
                "{command}"
            );
        }
    }

    #[test]
    fn white_light_apply_needs_an_explicit_selection() {
        let apply = [
            "subraumctl",
            "white-light",
            "apply",
            "--warm",
            "1",
            "--cold",
            "2",
        ];
        assert!(Cli::try_parse_from(apply).is_err());
        assert!(Cli::try_parse_from(apply.into_iter().chain(["--all"])).is_ok());
        assert!(Cli::try_parse_from(apply.into_iter().chain(["--all", "--cell", "x"])).is_err());
    }

    #[test]
    fn read_commands_are_status_with_a_get_alias() {
        for service in [
            "white-light",
            "alert",
            "smoothiesaur",
            "heizung",
            "climate",
            "power",
            "music",
        ] {
            for read in ["status", "get"] {
                assert!(
                    Cli::try_parse_from(["subraumctl", service, read]).is_ok(),
                    "{service} {read}"
                );
            }
        }
        // The old name of `alert status` keeps working.
        assert!(Cli::try_parse_from(["subraumctl", "alert", "led", "--watch"]).is_ok());
    }

    #[test]
    fn a_resumed_session_needs_a_fixed_client_id() {
        let cli = Cli::try_parse_from(["subraumctl", "--no-clean-session", "status"]).unwrap();
        assert!(cli.validate().is_err());
        let args = [
            "subraumctl",
            "--no-clean-session",
            "status",
            "--client-id",
            "me",
        ];
        assert!(Cli::try_parse_from(args).unwrap().validate().is_ok());
    }

    #[test]
    fn audio_read_back_is_feature_gated() {
        let status = Cli::try_parse_from(["subraumctl", "audio", "status"]);
        assert_eq!(status.is_ok(), cfg!(feature = "audio-pulse"));
        let option = Cli::try_parse_from(["subraumctl", "tui", "--pactl", "/bin/true"]);
        assert_eq!(option.is_ok(), cfg!(feature = "audio-pulse"));
        assert!(Cli::try_parse_from(["subraumctl", "audio", "mute", "hack"]).is_ok());
    }

    #[cfg(feature = "audio-pulse")]
    #[test]
    fn audio_hosts_are_repeatable_and_override_the_defaults() {
        use subraumctl_audio::{AudioRoom, Options, Place};

        let cli = Cli::try_parse_from([
            "subraumctl",
            "audio",
            "status",
            "--audio-host",
            "elab=knusper:4713",
            "--audio-host",
            "make=,master=10.0.0.1:4713",
            "--pactl",
            "/opt/pactl",
        ])
        .unwrap();
        let options = Options::from(&cli.resolved_global());
        assert_eq!(
            options.hosts.get(Place::Room(AudioRoom::Elab)),
            Some("knusper:4713")
        );
        assert_eq!(options.hosts.get(Place::Room(AudioRoom::Make)), None);
        assert_eq!(
            options.hosts.get(Place::Room(AudioRoom::Hack)),
            Some("gretel")
        );
        assert_eq!(
            options.server(Place::Master).as_deref(),
            Some("tcp:10.0.0.1:4713")
        );
        assert_eq!(options.pactl, PathBuf::from("/opt/pactl"));

        for args in [
            ["subraumctl", "tui", "--audio-host", "hack=localhost"].as_slice(),
            &[
                "subraumctl",
                "audio",
                "--audio-host",
                "hack=localhost",
                "connections",
            ],
        ] {
            let options = Options::from(&Cli::try_parse_from(args).unwrap().resolved_global());
            assert_eq!(
                options.hosts.get(Place::Room(AudioRoom::Hack)),
                Some("localhost")
            );
        }

        assert!(
            Cli::try_parse_from(["subraumctl", "audio", "status", "--audio-host", "x"]).is_err()
        );
        assert!(Cli::try_parse_from(["subraumctl", "audio", "disconnect"]).is_err());
        assert!(Cli::try_parse_from(["subraumctl", "audio", "disconnect", "--all"]).is_ok());
        assert!(Cli::try_parse_from(["subraumctl", "audio", "connect", "hack:notify"]).is_ok());
    }

    #[test]
    fn rejects_out_of_range_laser_power() {
        assert!(Cli::try_parse_from(["subraumctl", "smoothiesaur", "laser", "256"]).is_err());
    }

    #[test]
    fn parses_tui_theme_colors() {
        let cli = Cli::try_parse_from([
            "subraumctl",
            "tui",
            "--theme",
            "high-contrast",
            "--accent-color",
            "teal",
            "--error-color",
            "rgb(255,80,80)",
        ])
        .unwrap();
        match cli.command {
            CliCommand::Tui(args) => {
                assert_eq!(args.theme, Some(ThemePreset::HighContrast));
                assert_eq!(args.accent_color.as_deref(), Some("teal"));
                assert_eq!(args.error_color.as_deref(), Some("rgb(255,80,80)"));
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }
}
