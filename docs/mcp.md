# Restricted MCP server

## Goal and access boundary

The MCP server deliberately **cannot access everything subraumctl can access**.
Its goal is to prevent an agent from reading user data or controlling critical
equipment through unrestricted CLI/MQTT access. Only explicitly registered tools
are available, and config permissions restrict both discovery and execution.

There is no arbitrary subscription, watch/monitor, file-reading, shell, or generic
CLI tool. Device reads use fixed status topics, the bounded heating EDI API or
fixed climate/power queries. They return selected decoded fields, including climate
location tags, rather than raw payloads. Broker addresses,
credentials, HTTP response bodies, and raw backend errors are not tool results.
Allowed status fields still describe the space; set their groups to `x` if that
information should not be shared.

Pizzamat reads return the ordering service's text replies, including participant
names and food choices. This free text is cut to 4000 characters and loses
control characters other than line breaks; MPD titles are bounded the same way. It uses a separate AMQP endpoint and Pizzamat order identity;
see [Pizzamat setup and tools](pizzamat.md). `pizzamat = "x"` disables this group.

**Every group is read-only by default.** A write tool exists only when its group
is set to `"w"` in the config file, so a server started without `--config` cannot
change anything. Groups without read tools (`dmx`, `outlet`, `system`, `publish`)
therefore expose nothing by default.
**`publish = "w"` explicitly bypasses the command restrictions:** any MQTT topic
and literal payload is permitted, even for otherwise disabled groups. It does
not read payload files. Leave it unset to preserve the restricted command boundary.
`system = "w"` enables `system_telinit`, which can switch room systems off.
These permissions govern MCP, not CLI/TUI access or other tools granted to the
agent by its host.

## Start it

```sh
cargo build --release --features mcp
./target/release/subraumctl --broker tcp://mqtt.subraum.c3pb.de:1883 \
  mcp --config ./docs/mcp.toml
```

Alternatively: `nix build .#subraumctl-mcp`, then `./result/bin/subraumctl mcp`.
MCP is absent from default builds. Even an MCP-enabled build starts the server
only with the explicit `mcp` subcommand, using stdio, not a network listener.

Configure your MCP client to launch the binary, for example:

```json
{
  "mcpServers": {
    "subraum": {
      "command": "/absolute/path/to/subraumctl",
      "args": ["mcp", "--config", "/absolute/path/to/mcp.toml"]
    }
  }
}
```

Broker/credential environment variables and global options work as in the CLI.
The Smoothiesaur URL is configured at startup, never by tool arguments. Stdout
contains only MCP messages; diagnostics go to stderr. `MQTT_C_CLIENT_TRACE` and
`MQTT_C_CLIENT_TRACE_LEVEL` are removed from the environment at startup, because
the MQTT library would otherwise write its trace, payloads included, to stdout.
Close stdin or send SIGINT/SIGTERM to stop. A write tool that is already running
is allowed to finish first (bounded by its own timeouts, at most 60 seconds);
writes that have not started are dropped.
Use `--dry-run mcp ...` to validate commands without any device IO: writes return
a preview and `submitted: false`; live reads return a preview without data.
Static catalogues still return their data.

## Results, errors and units

The server sends `instructions` during initialization that describe the tool
groups, the permission model, the result shape and the units below.

Every tool result is one JSON object (`structuredContent`, repeated as JSON text):

- `dry_run` (boolean) is always present: `true` when the server runs with
  `--dry-run` and nothing was sent.
- Write tools always have `submitted` (boolean): `false` in a dry run. `true`
  means the command was sent, not that the device confirmed it.
- Failures have `isError: true` and `error` (text) instead of data, for example
  `{"dry_run": false, "error": "MPD connection failed"}`.

Argument errors name the argument and the valid values, for example
``invalid argument `group`: unknown value "kitchen"; valid values: …``.

Temperatures are in degrees Celsius, humidity in percent, power in watts, money
in euros. Durations are in minutes (`duration_minutes`, `remaining_minutes`,
`window_minutes`) unless the field name says `_seconds` or `_ms`; timestamps
are Unix milliseconds (`_ms`).

## Config

Copy [mcp.toml](mcp.toml) and edit `[tools]`. The file is read once at startup;
restart to change permissions. With no `--config`, or with missing entries,
the defaults below apply. No config file is auto-discovered. Unreadable files,
unknown keys, duplicate entries, and invalid permissions abort startup.

- `r`: read operations only.
- `w`: read and write operations supported by the group.
- `x`: disabled; hidden from `tools/list` and rejected on direct calls.

Every group that is write-enabled prints a startup warning, with a stronger
one for `outlet`, `smoothiesaur` and above all `publish`. An explicit `r` on a
group without read tools prints a warning too. These warnings also appear with
`--quiet`/`RUST_LOG=off`.

The default for every group is `r`. Releases before this change enabled writes
for `dmx`, `white_light`, `alert`, `system`, `heizung`, `pizzamat` and `music`
by default; add `"w"` for the groups an agent should control.

| Config group | Read tools (default) | Write tools (need `"w"`) |
|---|---|---|
| `dmx` | — | `dmx` |
| `white_light` | `white_light_cells`, `white_light_status` | `white_light_apply` |
| `outlet` | — | `outlet` |
| `alert` | `alert_led` | `alert_radiation`, `alert_sob` |
| `system` | — | `system_telinit` |
| `heizung` | `heizung_rooms`, `heizung_status` | `heizung_set` |
| `climate` | `climate_status`, `climate_history` | — |
| `power` | `power_status`, `power_history` | — |
| `smoothiesaur` | `smoothiesaur_status` | `smoothiesaur_relay`, `smoothiesaur_laser`, `smoothiesaur_zero` |
| `pizzamat` | `pizzamat_list`, `pizzamat_services` | `pizzamat_start`, `pizzamat_join`, `pizzamat_add`, `pizzamat_remove`, `pizzamat_clear`, `pizzamat_commit`, `pizzamat_lock`, `pizzamat_unlock`, `pizzamat_reset`, `pizzamat_set_default`, `pizzamat_service_add`, `pizzamat_service_remove` |
| `music` | `music_status`, `music_stations` | `music_play`, `music_pause`, `music_next`, `music_previous`, `music_station` |
| `strichliste` (build feature) | `strichliste_balance`, `strichliste_rank` | `strichliste_pay`, `strichliste_add` (also require `--strichliste-mcp-writes`) |
| `presence` (build feature `user`) | `presence_list` | — |
| `status` | `status` | — |
| `publish` | — | `publish` |

Examples of tool arguments: `dmx` accepts
`{"group":"subraum.all","animation":"rainbow"}`; `white_light_apply` accepts
`{"warm":128,"cold":200,"all":true}` or a `cells` array instead of `all`.
Switches use `"state":"on"`/`"off"`. The advertised schemas list enum choices.

`heizung_status` accepts `{"rooms":["hack","make"]}` (all rooms when omitted);
the former duplicate `heizung_get` was removed.
`heizung_set` accepts `{"rooms":["hack"],"temperature":21.5,"duration_minutes":120}`
or `{"all":true,"temperature":20}`. Reads return `target_celsius` and
`remaining_minutes` (the unit `heizung_set` takes), not measured temperatures. Heating uses its own startup-configured AMQP endpoint
and `--heizung-timeout`, independently of MQTT `--broker`/`--wait`.
See [heating commands and protocol](heizung.md) for details.

`climate_status` accepts an optional `mode`: `average` (15-minute means, default)
or `latest` (includes per-metric sample timestamps). It returns measured room
temperature and humidity by location. It uses the startup-configured
`--influx-url` and `--influx-timeout`, independently of MQTT and heating.
See [climate readings and protocol](climate.md).

`power_status` accepts the same optional `mode` and reports `l1_watts`,
`l2_watts`, `l3_watts` and `total_watts`. Latest reads return one meter record
with `sample_time_ms`; averages cover the last 15 minutes. It shares the InfluxDB
startup options. See [power readings and protocol](power.md).

`music_status` reads the MPD server configured at startup and returns the
playback state, title, elapsed time and volume. `music_stations` returns the
static station ids and names; `music_station` accepts
`{"station":"groovesalad"}`. `music_play`, `music_pause`, `music_next` and
`music_previous` take no arguments. The default MPD endpoint is
`audiomaster:6600`; see [music playback and stations](music.md).

Strichliste tools require `mcp` and the default-enabled `strichliste` build feature. The account
and API URL are fixed by startup options/environment. Balance and rank return
only the configured user's values; there are no recipient, search, other-user,
transfer or history tools. Both payment tools require
**both** `strichliste = "w"` and `--strichliste-mcp-writes` (or
`SUBRAUMCTL_STRICHLISTE_MCP_WRITES=true`). They accept only `{"amount":1.25}` in
euros, and set the transaction comment to exactly `triggered by mcp`.
See [Strichliste setup and API contract](strichliste.md).

`presence_list` takes no arguments and returns who is logged in at the space
(`users` with `user`, `logged_in`, `logged_in_since`, `eta` and `eta_text`,
as [`presence list --json`](presence.md) prints them) plus the service's own
text in `message`; `users` is `null` when that text could not be read as a
list. Names are cut to 300 characters and the text to 4000. This
tells the agent who is in the room: set `presence = "x"` to keep that from it.
There are deliberately no login, logout or ETA tools, and `presence = "w"`
adds none: a login is announced in the room and belongs to a person. The tool
uses the startup-configured `--presence-amqp-url` and `--presence-timeout`.
See [presence](presence.md).

### Climate and power history

`climate_history` and `power_history` expose the same bucketed history as the TUI
graphs. Call with `{}` for the last hour or `{"minutes":360}` for six hours.
`minutes` must be a whole number from 1 to 43200 (30 days). `max_points`
(1 to 600, default 60) limits the samples per series: neighbouring buckets are
averaged to fit and `bucket_ms` grows accordingly. Use `{"max_points":600}` for
the full resolution. Climate means the
existing room temperature/humidity sensors, not outdoor weather or forecasts.

Each tool performs a one-shot read using the startup InfluxDB endpoint and timeout.
The existing `climate` / `power` permissions apply: `r` or `w` enables status and
history; `x` hides both and rejects direct calls. No `mode`, watch, endpoint, or
arbitrary query arguments are accepted. `--dry-run` returns the database, domain,
window and generated query without HTTP requests.

Results contain `domain`, `window_minutes`, `start_ms`, `end_ms`, `bucket_ms`,
`aggregation: "mean"`, and a `series` array. Each series has:

- `name`: room location, or `L1`, `L2`, `L3`, `Total`.
- `metric`: `temperature`, `humidity`, or `power`.
- `unit`: `°C`, `%`, or `W`.
- `samples`: objects with `time_ms` (Unix milliseconds, bucket start) and `value`
  (number or null). Missing values stay null; absent series are omitted.

Queries use approximately 600 equal buckets per series (at most 601 including
the final partial bucket), before `max_points` is applied. Bucket timestamps are not individual sensor sample
times. Values are bucket means regardless of the status tool's sampling mode.
Power is in watts, with negative values preserved and Total read from `P∑`;
these values are not energy totals in kWh. Failed/partial responses return an
error rather than invented readings. Request cancellation stops history reads.

Live MQTT device reads are one-shot snapshots, using retained messages where available.
`--wait` bounds collection (default 3 seconds, clamped to 1–30 in MCP); a read
returns as soon as every topic arrived, or 300 ms after the last message; missing
values are `null`, malformed numeric/boolean readings are `null`, and unknown
alert conditions become `unknown`. MQTT sessions are always clean; MCP rejects
`--no-clean-session` to prevent inherited subscriptions. Device IO is serialized.
Write success means submitted, not confirmed physical state; a failed/cancelled
multi-cell write may have submitted earlier actions. Backend errors are fixed
texts such as `MPD connection failed`, without addresses, credentials or library
messages, so an MCP client cannot obtain them by provoking failures. The detail
is logged to stderr at `warn` level for the operator.
