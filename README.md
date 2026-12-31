# subraumctl

Rust CLI and keyboard-driven TUI for the subraum MQTT control system.

> [!CAUTION]
> This is completely slopped, because we do not care about it.
> The current system is so utterly bad, that even this slop-bomb is lightyears
> better.
> I spend about $1 USD on it with deepseek.

[Command line conventions: errors, dry runs, JSON output, option placement and audio commands](docs/cli.md)

[MCP server usage and permissions](docs/mcp.md)

[Heating controls and per-room status in the TUI and MCP](docs/heizung.md)

[Room climate readings in the CLI, TUI and MCP](docs/climate.md)

[Power consumption readings in the CLI, TUI and MCP](docs/power.md)

[Pizzamat ordering in the CLI, TUI and MCP](docs/pizzamat.md)

[MPD music playback and radio stations in the TUI, CLI and MCP](docs/music.md)

[Audio read-back from the room sound servers and playing from this computer (`audio-pulse` feature)](docs/audio.md)

[Soundboard search and playback over EDI AMQP in the CLI and TUI](docs/soundboard.md)

[Presence: who is in the subraum, login, logout and ETAs in the CLI, TUI and MCP](docs/presence.md)

[Strichliste 0.11.0 accounts, payments and transfers in the CLI, TUI and MCP](docs/strichliste.md)

[TUI theme: presets, color flags and the saved theme file](docs/theme.md)

[Configuration file, the `config` command and the Settings tab](docs/config.md)

[Network detection: is this computer in the subraum, for scripts and the TUI](docs/network.md)

[Self-update from GitHub releases: commands, when checks happen and when it is refused](docs/update.md)

# MQTT commands

Besides the feature-specific commands documented above, four commands talk to
the MQTT broker directly. The broker is selected with `--broker` (or
`SUBRAUMCTL_BROKER`); `subraumctl <command> --help` lists every option.

| Command | Purpose |
| --- | --- |
| `status` | Connect, then print broker information and the alert condition |
| `publish <topic> [payload]` | Publish an arbitrary message; `--payload-file <path>` reads the payload from a file, `--retain` sets the retain flag |
| `subscribe <topic-filter>` | Print messages matching a topic filter; `--count <n>` stops after `n` messages (default 1, `0` means until the timeout) |
| `monitor` | Stream decoded status topics; `--kind alert\|white-light\|smoothiesaur\|all` selects the group, `--duration <secs>` stops after that time |

The global `--wait <secs>` option (default 3) is the timeout for `status` and
`subscribe`. Status reads return earlier: as soon as every expected topic
arrived, or 300 ms after the last message once the broker has sent something.

```sh
subraumctl status
subraumctl publish edi/cmd/dmx '{"args":"subraum.all rainbow"}'
subraumctl subscribe 'smoothie/#' --count 0 --wait 30
subraumctl monitor --kind smoothiesaur --duration 30
```

# TUI keys

`subraumctl tui` opens the keyboard-driven interface. These keys mean the same
on every tab; **?** lists the keys of each tab. While a text field is active
every character is typed into it and **Esc** leaves the field.

| Key | Action |
| --- | --- |
| `?` | Help |
| `Tab` / `Shift+Tab` | Cycle focus: sidebar, content, traffic, log |
| `[` / `]` | Previous / next tab |
| `Enter` | Activate the selected item |
| `r` | Refresh the current tab (a hint is shown where there is nothing to refresh) |
| `C` | MQTT connection menu: connect, disconnect, reconnect, with the current state and broker |
| `S` | Toggle safe mode |
| `Ctrl+L` / `Ctrl+G` | Toggle / focus the application log |
| `Ctrl+T` | Focus the traffic pane |
| `q` | Close the popup or pane, else back to Overview, else ask to quit |
| `Q`, `Ctrl+C` | Quit immediately |

Tabs that talk to a backend send one request at a time. A command issued while
a tab is waiting is queued and sent when the answer arrives; only the latest
one is kept, and the tab says that a command is queued. Automatic polls are
skipped while a tab is busy.

Every tab shows the same things the same way: `?` is an unknown value, `—` a
value that does not exist, ages read `12s ago`, and data that survived a failed
read is marked `STALE`.

Below 80x24 the interface is replaced by a "terminal too small" notice; until
the terminal is enlarged only `Q` and `Ctrl+C` do anything.

Status bar messages disappear after 12 seconds, errors after 30; errors stay
in the application log (`Ctrl+L`). Automatic polls only report failures: a
successful poll writes neither a status message nor a traffic entry.

# Issues

Issues are disabled. If you find an issue, send patches.

# Build features

Every optional part is a Cargo feature of the root package. Three bundles
group them:

| Bundle | Features |
| --- | --- |
| `default` | `strichliste`, `config`, `user`, `netdetect` |
| `desktop` | `default`, `tui-mouse`, `audio-pulse` |
| `full` | `desktop`, `mcp` |

```sh
cargo build --release                         # default
cargo build --release --features desktop
cargo build --release --features full
cargo build --release --no-default-features   # none of the features below
```

| Feature | Adds |
| --- | --- |
| `strichliste` | Strichliste commands and TUI tab; with `mcp` also its restricted MCP tools |
| `config` | the [configuration file](docs/config.md), `config` command and Settings tab |
| `user` | `--user` and [presence](docs/presence.md): login, logout, ETAs |
| `netdetect` | [network detection](docs/network.md): `network status` and the TUI's check before it connects |
| `tui-mouse` | mouse interaction in the TUI |
| `audio-pulse` | [audio read-back](docs/audio.md) and playing from this computer into a room; needs `pactl` at run time |
| `mcp` | the [MCP server](docs/mcp.md) |
| `self-update` | [`subraumctl update`](docs/update.md); in no bundle, switched on only for release archives |

Without the `config` feature every option is still a flag with an environment
variable and a built-in default.

# Source layout

The repository is a Cargo workspace. The `subraumctl` package at the root runs
the commands; everything else lives under `crates/`:

| Layer | Packages |
|---|---|
| Shared | `core` (output, dry runs, logging), `theme`, `config` (configuration file), `netdetect` (network detection) |
| AMQP | `edi` (client), `soundboard`, `pizzamat`, `heizung`, `presence` |
| MQTT | `mqtt` (client, control actions, decoding), `smoothiesaur` |
| HTTP | `http` (error reporting), `influx`, `climate`, `power`, `history`, `strichliste` |
| MPD | `music` |
| pactl | `audio` (room sound server state, soundboard volume, tunnels; `audio-pulse` feature) |
| Front ends | `cli` (command line definition), `tui`, `mcp` |
| Optional | `update` (self-update from GitHub releases, feature `self-update`) |

A new part goes into a package of its own on top of the client it uses.

```sh
cargo test --workspace --features mcp           # everything
cargo test --workspace --exclude subraumctl-mcp # without the MCP server
```

The MCP package switches on the `mcp` subcommand for the whole build, so it is
either tested with `--features mcp` or left out.

# Local testing

`cargo run --example fake_infra` starts loopback stand-ins for MQTT (with
retained status topics), MPD, Strichliste, InfluxDB and the smoothiesaur command
endpoint, and prints the flags that point `subraumctl` at them. Use it to try
the CLI and TUI away from the space. The AMQP services (Heizung, Pizzamat,
Soundboard, presence) are not covered. Do not point presence commands at the
real service to try them: every login and logout is announced in the room.

`scripts/amqp-tests.sh` runs the ignored AMQP tests against a throwaway RabbitMQ
container. It needs Docker, or Podman with `CONTAINER_RUNTIME=podman`; extra
arguments are passed on to the test binaries.

The render benchmarks are ignored tests that print frame times. Run them in
release mode:

```sh
cargo test --release -p subraumctl-tui --all-features benchmark_ -- --ignored --nocapture
```

The regular test `render_stays_within_budget` fails when the median frame takes
longer than 50 ms. Set `SUBRAUMCTL_RENDER_BUDGET_MS` to override that budget, for
example on a slow or heavily loaded machine.

# Release builds

Every push to `master` (including merged pull requests) first runs
`nix flake check`. Only when that passes, it builds and tests native
Linux binaries for x86_64 and aarch64, then publishes eight `.tar.gz` archives and a
`SHA256SUMS` file as a GitHub prerelease in this repository's **Releases** page.
Each architecture has four variants, one per feature bundle of the root
`Cargo.toml` and one without any feature:

| Archive suffix | Contains |
| --- | --- |
| `-none.tar.gz` | the MQTT, EDI and HTTP commands and the TUI |
| `-default.tar.gz` | adds `strichliste`, `config`, `user` (presence) and `netdetect` |
| `-desktop.tar.gz` | adds `tui-mouse` and `audio-pulse` (needs `pactl` at run time) |
| `-full.tar.gz` | adds `mcp` |

Every archive is also built with `self-update`, so `subraumctl update` replaces
the binary with the newest release of the same variant; see
[Self-update](docs/update.md). A build from source or from Nix has no
`self-update` unless it is asked for, and refuses to update itself.

The flake check and all eight builds must pass before publishing. Releases
are built one at a time in push order, because `subraumctl update` takes the
release published last as the newest. When several pushes wait, only the
newest of them is built.

Versions use the Cargo package version followed by `-g` and the first 12
characters of the commit hash, for example `0.1.0-g7291030abcde`, with a
`v0.1.0-g7291030abcde` release tag. This is a SemVer prerelease, and the binary's
`--version` reports the same version. Development builds also include the
current commit hash in `--version` when built from a Git checkout. Version
stamping happens only in the release build checkout; the committed Cargo version
remains the base version.

Archives contain `subraumctl` and this README, preserving the binary's executable
permissions. The binaries require Linux with glibc 2.39 or newer and OpenSSL 3,
such as Ubuntu 24.04. Download the archive for your architecture and preferred
variant, along with `SHA256SUMS`, verify it with
`sha256sum --check --ignore-missing SHA256SUMS`, and extract it with `tar -xzf`.
Enter the extracted directory and run `./subraumctl --help`.

# License

[WTFPL version 2](LICENSE)
