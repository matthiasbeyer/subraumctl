# Configuration file

`subraumctl` reads defaults for its options from a TOML file. The file is
optional and every option keeps one rule:

command line flag > environment variable > configuration file > built-in default

The file needs the `config` build feature, which is on by default. Without it
none of the options and commands on this page exist.

## Location

`$XDG_CONFIG_HOME/subraumctl/config.toml`, or `~/.config/subraumctl/config.toml`
when `XDG_CONFIG_HOME` is unset or not an absolute path. `subraumctl config
path` prints it.

| Option | Environment | Effect |
|---|---|---|
| `--config-file <PATH>` | `SUBRAUMCTL_CONFIG` | read and edit this file instead |
| `--no-config` | `SUBRAUMCTL_NO_CONFIG=true` | ignore the file |

Both are global and may appear anywhere on the command line. A missing default
file is not an error; a missing file named with `--config-file` is.
`mcp --config` is a different option: it names the MCP permissions file, see
[MCP](mcp.md).

## Format

```toml
broker = "tcp://mqtt.example:1883"
user = "joni"
mpd-address = "audiomaster:6600"
heizung-timeout = 30

[tui]
view = "lighting"
graph-layout = "overlay"
graph-minutes = 120
no-safe-mode = true
```

| Where | Keys |
|---|---|
| top level | the long names of the global options (`broker`, `user`, `keep-alive`, …) and of the service options (`mpd-address`, `heizung-timeout`, `pizzamat-user`, …) |
| `[tui]` | the options of the `tui` command: `view`, `graph-layout`, `graph-minutes`, `theme`, `no-connect`, `no-safe-mode` and the `*-color` options |

A key is the option's long name without the leading dashes; `_` may be written
for `-`. `subraumctl config show` lists every key. The keys come from the
command line definition, so a new option is a valid key without further work.

An option that may be given several times is an array in the file
(`network-ssid = ["Subraum", "Gast"]`). `config set` and the Settings tab take
its values separated by commas.

| Option kind | Value in the file |
|---|---|
| flag (`--no-safe-mode`) | `true` or `false` |
| repeatable flag (`--verbose`) | a number: `verbose = 2` is `-vv` |
| option with a value | a string or a number |

A value is checked exactly like the flag's value. A flag set to `true` in the
file cannot be switched off on the command line; use `--no-config` or edit the
file. A service key only has an effect on commands that accept the option
(see [where options go](cli.md#where-options-go)), and `[tui]` only on `tui`.
`config-file` and `no-config` cannot be set in the file. The theme's colors
saved from the Theme tab stay in [`theme.toml`](theme.md).

Passwords (`password`, `mpd-password`) are stored as plain text. The file is
created readable by its owner only; prefer the environment variables on shared
machines.

## Errors

A key that is no option of the running build is skipped with a warning on
stderr (`--quiet` hides it). One file serves every build on a computer, and a
build without a feature does not know that feature's options: `audio-host`
means nothing to a build without `audio-pulse`. A misspelt key gets the same
warning, so read it.

```text
subraumctl: warning: config file /home/joni/.config/subraumctl/config.toml: brokr is not an option of this build and is ignored (see `subraumctl config show`)
```

A value of the wrong type or a value the option rejects stops every command
with exit status 2. The message names the file and the key.
`config path`, `config set` and `config unset` still work, so the file can be
repaired with them; `config show` reports the same error.

```text
error: config file /home/joni/.config/subraumctl/config.toml: keep-alive: invalid value '0' for '--keep-alive <KEEP_ALIVE>': 0 is not in 1..=3600
error: config file /home/joni/.config/subraumctl/config.toml: tui.no-safe-mode: --no-safe-mode is a flag: use true or false
```

## Commands

```sh
subraumctl config path
subraumctl config show
subraumctl config set user joni
subraumctl config set tui.view lighting
subraumctl config set tui.no-safe-mode true
subraumctl config unset tui.view
```

| Command | Effect |
|---|---|
| `config path` | print the path of the file |
| `config show` (`get`) | list every option with its source and effective value |
| `config set <key> <value>` | check the value like the flag's value, then write it |
| `config unset <key>` | remove the key; also removes a key the file should not have |

Options of `tui` are written `tui.<name>`. `set` and `unset` change one line
and keep comments, order and spacing of the rest. A file with dotted keys,
inline tables or multi-line values is rewritten in a plain layout instead,
without its comments.

```console
$ subraumctl --wait 9 config show
broker                   default  tcp://mqtt.subraum.c3pb.de:1883
user                     file     joni
password                 env      ********
wait                     flag     9
…
tui.view                 file     lighting
```

The source is `flag`, `env`, `file` or `default`. An option without a value
shows `-`. Passwords are shown as `********`, and so are the user name and
password inside a URL. A service option given as a flag is only visible to
`config show` on a command that accepts it; its environment variable and file
value are always shown.

`--json` prints one object per option, or one object for the other commands:

| Command | Object |
|---|---|
| `config path` | `{"path":"…","exists":true}` |
| `config show` | `{"key":"tui.view","value":"lighting","source":"file","secret":false}`; `value` is `null` when unset and masked for secrets |
| `config set`, `config unset` | `{"path":"…","change":"user = \"joni\""}` |

`--dry-run` prints the change without writing:

```console
$ subraumctl --dry-run config set user joni
dry-run: file write /home/joni/.config/subraumctl/config.toml user = "joni"
```

## Settings tab

`subraumctl tui --view settings` opens the Settings tab. It lists the same
options as `config show` in four columns: the option, the value in effect, its
source, and what the file says.

The options stand under the headings they have in `--help` (MQTT, Global,
Network detection, …). An option without a value shows what the program uses
then, dimmed, where its help text says so: `client-id` shows
`subraumctl-<8 hex>`. `config show` prints the same in parentheses.

| Key | Action |
|---|---|
| `↑` `↓` `PgUp` `PgDn` | select an option |
| `Enter` | edit the value in a text field; a flag toggles at once |
| `x` | remove the option from the file |
| `a` | apply the edits: restart the TUI, after a confirmation |
| `r` | read the file again |
| `Esc` | leave the text field without saving |

An edit is checked like the flag's value and written to the file at once.
Passwords are masked in the list and while they are typed. Nothing is sent to
the subraum, so safe mode does not ask for confirmation. With `--no-config`
the tab is read-only.

When an edit takes effect depends on the option:

| Mark | Meaning |
|---|---|
| `•` after the option | the edit applies to the running session at once |
| `*` after the file value | the file differs from the value in effect; the edit applies at the next start |

A value from a flag or an environment variable keeps winning over the file,
now and after any restart. Such an edit is saved, changes nothing, and gets
no `*`; the status line says which of the two wins.

### Applying by restart

`a` restarts the TUI in place with the arguments and the environment it was
started with, so every `*` edit applies. It always asks first, also with safe
mode off, and the popup lists what the restart interrupts in this run:

- The MQTT connection drops and is made again (with `--no-connect` it stays
  closed).
- Audio tunnels of this run are removed.
- With `--auto-logout` you are logged out if this run logged you in, and with
  `--auto-login` you are logged in again. The room hears both.

A restart is an exit followed by a start; see
[the restart after an update](update.md#in-the-tui), which works the same way.
Without a `*` edit, `a` only says that there is nothing to apply. When the
only edits are overridden by a flag or an environment variable, it says that
instead: a restart would not change them.

### Options that apply at once

Only `user` does, in a build with presence. A new name is used from the next
command on: for MQTT commands, heating, soundboard, presence and, unless
Pizzamat has a name of its own (`--pizzamat-user` or typed on its tab), for
Pizzamat orders. Removing the option means no personal name: commands are
sent as `subraumctl`, and login, logout and ETA are refused as when started
without `--user`. A command already on its way keeps the old name.

The name is not changed while this run has a login of its own that is not
logged out again, or waits for the answer to one: `--auto-logout` would log
out the new name and leave the old one logged in. The status line says so,
the edit is saved and marked `*`. Log out on the Presence tab and save the
name again, or restart with `a`, which logs the old name out first. Changing
the name never sends a login or logout by itself, and `--auto-login` is not
repeated for the new name.
