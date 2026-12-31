# Command line conventions

These rules hold for every `subraumctl` command. `subraumctl <command> --help`
lists the options of that command.

## Errors and exit codes

A failed command prints one line to stderr and exits with status 1:

```text
subraumctl: failed to connect: [-1] TCP/TLS connect failure
```

The line is the error message followed by its causes, joined with `: `. It is
coloured only when stderr is a terminal and `NO_COLOR` is unset. Add `-v` for
the full report with source locations.

HTTP failures name the service and the kind of failure, never the URL:

```text
subraumctl: InfluxDB request failed: timed out
subraumctl: InfluxDB request failed: connection refused
subraumctl: InfluxDB request failed: DNS lookup failed
subraumctl: InfluxDB returned HTTP 502
subraumctl: Strichliste rejected the request (HTTP 400: Transaction boundary exceeded); nothing was booked
```

`-v` additionally logs the URL of the failed request, always without user
name and password. Names and comments from Strichliste are printed as they
are; only control characters are escaped.

| Exit status | Meaning |
|---|---|
| 0 | success |
| 1 | the command failed |
| 2 | usage error (unknown flag, invalid value); the message is clap's |
| 3 | `network status` only: this computer is outside the subraum network |
| 4 | `network status` only: the network could not be told (detection off, nothing to probe) |
| 141 | stdout was closed early, as in `subraumctl … \| head` |

Statuses 3 and 4 are answers, not failures: the result is on stdout and
nothing is printed to stderr. See [network detection](network.md).

## Dry runs

`--dry-run` validates the command and prints what would be sent, without
opening any connection. Every command uses the same format, one line per wire
action:

```text
dry-run: <transport> <action> <target> [<payload>]
```

```console
$ subraumctl --dry-run dmx subraum.all rainbow
dry-run: mqtt publish edi/cmd/dmx {"args":"subraum.all rainbow"}
$ subraumctl --dry-run white-light status
dry-run: mqtt subscribe light/esp/status/#
$ subraumctl --dry-run heizung set hack 21
dry-run: amqp publish cmd/heizung {"args":"set hack 21.0 -d 180","cmd":"heizung","user":"subraumctl"}
$ subraumctl --dry-run music pause
dry-run: mpd command audiomaster:6600 pause 1
```

With `--json` each action is one object with the same fields:

```json
{"dry_run":true,"transport":"mqtt","action":"publish","target":"edi/cmd/dmx","payload":"{\"args\":\"subraum.all rainbow\"}","retain":false}
```

| Field | Value |
|---|---|
| `dry_run` | always `true` |
| `transport` | `mqtt`, `http`, `amqp`, `mpd`, `tcp`, `local` or `file` |
| `action` | `publish` or `subscribe` (MQTT), the HTTP method, `publish` (AMQP), `command` (MPD), `connect` (TCP), `exec` (a program run on this computer), `write` (file) |
| `target` | MQTT topic, URL without credentials, AMQP `<exchange>/<routing key>`, MPD address, TCP `host:port`, the program, or the path of the [configuration file](config.md) |
| `payload` | what would be sent: a string, an object, or `null` for reads; for `local` the program's arguments |
| `retain` | MQTT publishes only |

`update` previews only its first request, the release list; what it would
download is known from the answer alone.

AMQP payloads omit the reply address (`src`), which only exists once a reply
queue has been created. Retained MQTT publishes read
`dry-run: mqtt publish (retain) <topic> <payload>` as text.

## JSON output

`--json` prints one JSON object per line on stdout, so streams (`--watch`,
`monitor`, `subscribe`) can be read line by line. Values are typed: booleans
and numbers are not wrapped in sentences, and an unknown value is `null`.
`--quiet` suppresses human output but not JSON.

| Command | Object |
|---|---|
| `status` | `{"broker":"tcp://…","client_id":"…","connected":true,"alert":"green"}`; `alert` is `null` when no condition was received within `--wait` |
| `alert status` | `{"alert":"green","dim":false}` |
| `white-light status` | one `{"cell":"LM3_…","on":true}` per cell; `on` is `null` for cells that did not report |
| `smoothiesaur status` | one object with `relays`, `temperatures_celsius`, `flow`, `safety` and `laser` |
| `smoothiesaur status --watch` | one object per message: `{"relay":"pump-primary","on":true}`, `{"temperature":"smoothie/coolant/reservoir","celsius":20.0}`, `{"flow":{…}}`, `{"safety":{…}}` or `{"laser":{…}}` |
| `monitor` | the objects above with an added `"kind"`: `alert`, `white-light` or `smoothiesaur` |
| `subscribe` | `{"topic":"…","payload":"…"}` |
| `network status` | `{"network":"inside","answered":"host:port","targets":["host:port"],"ssid":null,"ssid_matches":null,"gateway":"172.31.64.1","gateway_mac":"00:0d:b9:3c:b8:91","gateway_matches":true,"present":true,"elapsed_ms":12}`; see [network detection](network.md) |
| `update` | one object with `current`, `latest`, `update_available`, `can_self_update`, `refusal` and `updated`; see [Self-update](update.md) |

Alert names are `green`, `blue`, `contact`, `offworld`, `intruder`, `red`,
`self-destruct`, `biohazard` and `unknown`. Relay names are the ones
`smoothiesaur relay` accepts. Temperatures are keyed by their MQTT topic.

## Where options go

Only a few options are global and may appear anywhere on the command line:
the MQTT connection (`--broker`, `--client-id`, `--username`, `--password`,
`--keep-alive`, `--connect-timeout`, `--no-clean-session`, `--wait`),
`--user` (your name in the subraum, see [presence](presence.md)), the
[network detection](network.md) (`--network-probe`, `--network-timeout`,
`--network-ssid`, `--network-gateway-mac`, `--no-network-detect`),
`--config-file` and `--no-config` of the [configuration file](config.md), and
`--dry-run`, `--json`, `--quiet`, `--verbose`.

Every other service's options belong to the commands that use that service
and must follow the command name. They may come before or after a nested
subcommand:

```sh
subraumctl heizung --heizung-timeout 30 status
subraumctl heizung status --heizung-timeout 30
subraumctl --heizung-timeout 30 heizung status   # error: not a global option
```

| Options | Commands |
|---|---|
| `--strichliste-url`, `--strichliste-user-id`, `--strichliste-timeout` | `strichliste`, `tui`, `mcp` |
| `--strichliste-mcp-writes` | `mcp` |
| `--smoothiesaur-url` | `smoothiesaur`, `tui`, `mcp` |
| `--influx-url`, `--influx-timeout` | `climate`, `power`, `tui`, `mcp` |
| `--heizung-amqp-url`, `--heizung-timeout` | `heizung`, `tui`, `mcp` |
| `--soundboard-amqp-url`, `--soundboard-timeout` | `soundboard`, `tui`, `mcp` |
| `--presence-amqp-url`, `--presence-timeout` | `presence`, `tui`, `mcp` |
| `--auto-login`, `--auto-logout` | `tui`; both announce you in the room, see [presence](presence.md) |
| `--pizzamat-amqp-url`, `--pizzamat-user`, `--pizzamat-debug`, `--pizzamat-timeout` | `pizzamat`, `tui`, `mcp` |
| `--mpd-address`, `--mpd-password`, `--mpd-timeout` | `music`, `tui`, `mcp` |
| `--update-repo` | `update`, `tui` (builds with the `self-update` feature) |

Each option can also be set through its environment variable,
`SUBRAUMCTL_<SERVICE>_<NAME>` (for example `SUBRAUMCTL_HEIZUNG_TIMEOUT`).
The variable only has an effect on commands that accept the option. The MQTT
variables are `SUBRAUMCTL_BROKER`, `SUBRAUMCTL_USERNAME`,
`SUBRAUMCTL_PASSWORD`, `SUBRAUMCTL_MQTT_KEEP_ALIVE`,
`SUBRAUMCTL_MQTT_CONNECT_TIMEOUT` and `SUBRAUMCTL_MQTT_WAIT`. Network detection
reads `SUBRAUMCTL_NETWORK_PROBE`, `SUBRAUMCTL_NETWORK_SSID` and
`SUBRAUMCTL_NETWORK_TIMEOUT`.

A flag wins over its environment variable, which wins over the
[configuration file](config.md), which wins over the built-in default.

## User name

Commands that reach EDI carry the name of their sender in the payload field
`user`: the audio commands, `alert sob`, heating, Soundboard and Pizzamat.
`--user <name>` or `SUBRAUMCTL_USER` sets it, for the CLI, the TUI and the MCP
server alike. Without it the name is `subraumctl`, and the payloads in these
pages show that default.

```console
$ subraumctl --dry-run --user joni audio mute hack
dry-run: mqtt publish edi/cmd/mute {"args":"hack","user":"joni"}
```

The name must not be empty or contain control characters. Pizzamat orders use
`--pizzamat-user` if given and this name otherwise.

Every timeout is given in seconds and range-checked: service timeouts and
`--connect-timeout` and `--network-timeout` accept 1–120, `--keep-alive` 1–3600 and `--wait` 1–86400.

## Reading state

Every service's read command is called `status`, with `get` as an alias:
`white-light`, `alert`, `smoothiesaur`, `heizung`, `climate`, `power`,
`music`, `pizzamat` and `network` all accept both. `alert led` remains as an
alias of `alert status`. Presence is read with `presence list` (alias `ul`,
EDI's name for it).

`white-light apply` needs an explicit target: `--all` or one or more
`--cell <ID>`.

`--no-clean-session` resumes the broker-side session of a client id, so it
requires `--client-id`.

## Audio

`subraumctl audio` sends the same MQTT messages as the TUI's Audio tab. Rooms
are `hack`, `make`, `cook` and `elab`.

```sh
subraumctl audio mute hack
subraumctl audio unmute hack
subraumctl audio detach cook        # take the room off the audio master
subraumctl audio attach cook
subraumctl audio volume make 60
subraumctl audio volume make 120 --raise-maximum
```

| Command | Topic | Payload |
|---|---|---|
| `mute <room>` | `edi/cmd/mute` | `{"args":"<room>","user":"<user>"}` |
| `unmute <room>` | `edi/cmd/unmute` | same |
| `attach <room>` | `edi/cmd/ama` | same |
| `detach <room>` | `edi/cmd/amd` | same |
| `volume <room> <percent>` | `edi/cmd/volume` | `{"args":"<room> <percent>%","user":"<user>"}` |

`<user>` is `subraumctl` unless [`--user`](#user-name) is set.

Volume accepts 0–100 percent, or up to 200 with `--raise-maximum`.

The rooms do not report their state over MQTT. Builds with the `audio-pulse`
feature read it from the room sound servers instead and can play from this
computer into a room; see [audio read-back](audio.md):

```sh
subraumctl audio status [ROOM]     # volume, mute, attached; --json
subraumctl audio connect hack      # add an output that plays in the room
subraumctl audio connections
subraumctl audio disconnect hack   # or --all
subraumctl audio soundboard-volume hack 60   # notify.hack, through pactl, not EDI
```

Without that feature there is no audio status to read.

The other command groups have their own pages: [Pizzamat](pizzamat.md),
[Soundboard](soundboard.md), [presence](presence.md), [heating](heizung.md),
[climate](climate.md), [power](power.md), [music](music.md),
[Strichliste](strichliste.md), [network detection](network.md) and
[self-update](update.md).
