# Audio read-back and playing from this computer

The Audio tab and `subraumctl audio mute|unmute|attach|detach|volume` send
commands over MQTT to EDI ([command table](cli.md#audio)). Nothing reports the
result over MQTT, so on its own the tab shows `?` until a value was set in the
running session.

The optional build feature `audio-pulse` reads the real state from the sound
servers and lets this computer play into a room. It is not part of the default
build:

```sh
cargo build --release --features audio-pulse
```

It runs the `pactl` program (PulseAudio or PipeWire, from `pulseaudio-utils` or
`pipewire-pulse`); there is no library dependency. Without `pactl` the commands
below fail with one message saying so, the Audio tab says that there is no
read-back, and everything else works as before.

Commands are still sent over MQTT, with one exception: the
[soundboard volume](#soundboard-volume) of a room is set through `pactl` on
the room's host, because EDI cannot do it. `subraumctl` never sets the music
volume, a mute or a module on a room host through `pactl`.

## How the rooms are wired

| Place | Host | Sound server | Sinks |
|---|---|---|---|
| master | `audiomaster` | PulseAudio 17 | `audio.subraum` (music), `notify.subraum` (soundboard) |
| hack | `gretel` | PulseAudio 12.2 | `audio.hack`, `notify.hack` |
| make | `hensel` | PulseAudio 12.2 | `audio.make`, `notify.make` |
| cook | `hexe` | PulseAudio 12.2 | `audio.cook`, `notify.cook` |
| elab | `knusper` | not verified | `audio.elab`, `notify.elab` (assumed) |

The master sends its two sinks as RTP to multicast addresses. Every room host
has one `module-rtp-recv` per stream that plays what it receives into
`audio.<room>` or `notify.<room>`, which are `module-remap-sink` sinks on the
room's sound card. The servers accept anonymous TCP connections from the
space's network, which is what `pactl -s tcp:<host>` uses.

> [!NOTE]
> The sound server of `knusper` was not looked at. Its sinks are assumed to
> follow the pattern of the other rooms, `audio.elab` and `notify.elab`. If
> they are named differently, elab shows `no sink`.

A room whose host was removed with an empty `--audio-host <room>=` is shown as
`no host`.

## Reading the state

```console
$ subraumctl audio status
ROOM    HOST        MUSIC      SOUNDBOARD ATTACHED
hack    gretel      65%        73%        yes
make    hensel      host unreachable: Connection failure: Connection refused
cook    hexe        40% muted  73%        no
elab    knusper     50%        73%        yes
master  audiomaster 100%       100%       —
$ subraumctl audio status hack --json
{"rooms":[{"attached":true,"host":"gretel","music":{"muted":false,"receiver":true,"sink":"audio.hack","volume":65},"room":"hack","soundboard":{"muted":false,"receiver":true,"sink":"notify.hack","volume":73},"status":"ok"}]}
```

`status` (alias `get`) is read-only. Per room and stream it reports the sink
volume in percent (the loudest channel), mute, and whether the stream's RTP
receiver is loaded. Without a room it also reads the two master sinks.

A host that does not answer is `host unreachable` for its room (`"status":
"unreachable"` with the reason in `"error"`); the other rooms are still read
and the command succeeds. A room without a host has `"status":"no_host"`. A
sink the host does not have is `no sink` (`null` volume and mute). Hosts are
read at the same time, and every `pactl` call is ended after `--audio-timeout`
seconds, so a host that is switched off costs at most that long.

`--dry-run` prints the `pactl` calls instead of making them, in the
[shared dry-run format](cli.md#dry-runs):

```console
$ subraumctl --dry-run audio status hack
dry-run: local exec pactl -s tcp:gretel --format=json list sinks
dry-run: local exec pactl -s tcp:gretel list short modules
```

### What "attached" means

> [!NOTE]
> This is an assumption that could not be tested. A room counts as attached
> while a `module-rtp-recv` with `sink=audio.<room>` is loaded on its host. The
> EDI commands `amd` (detach) and `ama` (attach) are believed to unload and
> load that module. If they work differently, for example by moving or muting
> the stream, the attached column is wrong while volume and mute stay correct.

## Soundboard volume

```sh
subraumctl audio soundboard-volume hack 60
subraumctl audio soundboard-volume hack 120 --raise-maximum
```

This sets the volume of `notify.<room>`, the sink the soundboard and the
announcements play on.

> [!IMPORTANT]
> This command bypasses EDI. It runs
> `pactl -s tcp:<host> set-sink-volume notify.<room> <percent>%` against the
> room's sound server. EDI's `edi/cmd/volume` only reaches the music sink:
> sent with `notify.hack 60%` it was accepted and changed nothing, while the
> `pactl` call above changed the sink on `gretel`. So EDI does not know about
> the change and nobody is named as its author.

The limits are those of the music volume: 0 to 100 percent, up to 200 with
`--raise-maximum`. `--dry-run` prints the call, `--json` prints
`{"status":"set","room":…,"host":…,"sink":…,"volume":…}`. A room without a
host and a host that does not answer are errors. There is no such command for
the master.

```console
$ subraumctl --dry-run audio soundboard-volume hack 60
dry-run: local exec pactl -s tcp:gretel set-sink-volume notify.hack 60%
```

## In the TUI

The Audio tab has one card per room. `←` `→` select a card, every other key
acts on the selected room:

| Key | Action |
|---|---|
| `←` `→` | select the room |
| `↑` `↓`, `+` `-`, `Home` `End` | choose a volume on the slider; nothing is sent |
| digits | type an exact volume; `Enter` sends it |
| `,` `.` (or `<` `>`) | choose a [soundboard volume](#soundboard-volume); nothing is sent (`audio-pulse` only) |
| `Enter` | send the chosen volume; with a music and a soundboard volume chosen, both |
| `Esc` | discard what was chosen (a second `Esc` leaves the tab) |
| `m` | mute or unmute |
| `a` `d` | attach, detach |
| `A` `D` | attach, detach all rooms |
| `M` | raise the maximum volume to 200%, or lower it again |
| `p` | play from this computer to the room, or stop (`audio-pulse` only) |

A chosen volume that was not sent is shown next to the current one, as
`65%→55%` and as a marker beside the slider. It stays until it is sent or
discarded with `Esc`: selecting another room keeps it, and so does a new
reading from the room. In safe mode every command is confirmed as before.

Without `audio-pulse` the tab says that the build cannot read the volume, and
the cards show what was last sent in the running session, or `?`.

With `audio-pulse` the cards show what the rooms report:

- The slider, `muted`/`unmuted` and `attached`/`detached` are the state of
  `audio.<room>` whenever it is known. Otherwise they fall back to the last
  value set in the running session, or `?`.
- Below them each card shows the room's soundboard sink (`soundboard`, its
  volume, and `MUTED`), or `host unreachable`, `no host`, or `not read yet`.
  `,` and `.` choose a new volume for it, shown as `73%→60%` like the music
  volume, and `Enter` sets it through `pactl`; the worker then reads the room
  again. In safe mode this is confirmed with the `pactl` call in the preview;
  a music volume chosen at the same time is part of the same confirmation.
  The soundboard mute is only shown.
- A fifth card, `all rooms`, shows the two master sinks. EDI has no volume or
  mute command for all rooms at once, and the master's soundboard volume is
  not set from here, so there only `p`, `A` and `D` do something.

A terminal too narrow for the cards side by side (below 90 columns for the
tab, about 114 for the terminal) shows the card of the selected room and one
line per room with its music volume, mute, attach and play-to state.

Nothing is polled. When the tab is opened every host is read once and one
`pactl -s tcp:<host> subscribe` per reachable host is started; a host is read
again when it reports a sink, module or sink-input event (a burst of events is
one read). The subscriptions end when the tab is left and when the TUI exits.
A host that was unreachable is not asked again until the tab is opened again
or `r` is pressed.

After a volume, mute or attach command the tab shows the value that was sent
only until the room's sound server reports the change, which is then read
back. A volume that was chosen but not sent is kept.

`--no-connect` keeps its meaning: nothing is read automatically, and `r` on
the Audio tab reads once. `--dry-run` reads nothing.

## Playing from this computer

```sh
subraumctl audio connect hack          # music sink of one room
subraumctl audio connect hack:notify   # its soundboard sink
subraumctl audio connect master        # every attached room (alias: all)
subraumctl audio connections
subraumctl audio disconnect hack
subraumctl audio disconnect --all
```

| Target | Remote sink | Host |
|---|---|---|
| `hack`, `make`, `cook`, `elab` (same as `<room>:music`) | `audio.<room>` | the room's host |
| `<room>:notify` (same as `<room>:soundboard`) | `notify.<room>` | the room's host |
| `master`, `all` | `audio.subraum` | the master |
| `master:notify` | `notify.subraum` | the master |

`connect` loads a tunnel into the sound server of this computer:

```text
pactl load-module module-tunnel-sink server=tcp:<host> sink=<remote sink> sink_name=subraumctl.<remote sink> sink_properties=device.description=subraum-<room>
```

A new output with the sink name `subraumctl.<remote sink>` appears in the
volume control. PipeWire labels it `subraum-<room>`; PulseAudio labels it with
the remote sink's own description followed by `on <user>@<host>` and ignores
the requested description. The sink name is what identifies it.

Some desktops do not list it among the outputs. The volume applet of KDE
Plasma hides outputs that are not hardware until "Show virtual devices" is
switched on in its menu; its Applications tab, like `pavucontrol`, offers the
output per application either way.

The module is loaded at once, but the output only exists when the sound
server of this computer has reached the room's server. With PipeWire that took
several seconds where it was tried. `connect` therefore waits up to 15 seconds
for the output and prints a warning if it has not appeared (`output_ready` in
the JSON output); the TUI says `waiting for the output` and then `Connected`.

> [!WARNING]
> Everything played to that output is audible in the room, at the room's
> volume. `subraumctl` never changes the default output: choose the new output
> for each application that should play there, for example in `pavucontrol`,
> and disconnect when done.

The target `all` is the master sink that all attached rooms play; the option
`--all` of `disconnect` is something else, it removes every tunnel.

### Cleanup

The tunnel belongs to the sound server of this computer and stays loaded after
`subraumctl` has ended.

- There is no state file. Tunnels are found by their sink name: every module
  in `pactl list short modules` with `sink_name=subraumctl.…` is one.
- `connect` is idempotent: a tunnel that is already loaded is reported as
  `already connected` and not loaded again.
- `disconnect <target>` unloads that tunnel, `disconnect --all` every tunnel,
  whichever run created it.
- In the TUI, `p` on a card of the Audio tab connects or disconnects that
  room, or all rooms on the last card; the card says `play to: ON` or `off`
  (`no host` without a host). In safe mode connecting is confirmed;
  disconnecting is not.
- Tunnels created from the TUI are removed when it ends: on a normal exit,
  when a panic unwinds, and on `SIGINT`, `SIGTERM` and `SIGHUP`, which end the
  TUI the normal way.
- After a hard kill (`SIGKILL`, power loss of the terminal host aside) the
  tunnels stay. The next TUI start finds them by their name and offers to
  remove them; `subraumctl audio disconnect --all` does the same. A tunnel
  created with `subraumctl audio connect` is offered in the same way, because
  it cannot be told apart.

## Options

`subraumctl audio` and `subraumctl tui` accept these in `audio-pulse` builds:

| Option | Environment | Default | Meaning |
|---|---|---|---|
| `--audio-host <ROOM>=<HOST>` | `SUBRAUMCTL_AUDIO_HOST` (comma separated) | `hack=gretel`, `make=hensel`, `cook=hexe`, `elab=knusper`, `master=audiomaster` | sound server of a room or the master; repeatable; `<HOST>` may be `host:port`; an empty host (`make=`) removes it |
| `--pactl <PATH>` | `SUBRAUMCTL_PACTL` | `pactl` | the program to run |
| `--audio-timeout <SECONDS>` | `SUBRAUMCTL_AUDIO_TIMEOUT` | `3` | longest a single `pactl` call may take (1–60) |

Give all `--audio-host` options on the same side of the subcommand name: those
after it replace those before it.

## What is verified

Checked against a local PulseAudio 17.0 server and `pactl` 17.0 on loopback,
with sinks and modules named like those of a room host:

- the JSON printed by `pactl --format=json list sinks` (`name`, `mute`,
  `volume.<channel>.value`) and the tab-separated `pactl list short modules`,
- the event lines of `pactl subscribe`,
- `connect`, `connections` and `disconnect` with a real `module-tunnel-sink`.

The text form of `pactl list sinks`, used when `pactl` is too old for JSON,
matches the output captured from `gretel`.

Not verified, because the real hosts were not used for testing:

- reading the PulseAudio 12.2 room hosts with a newer `pactl` (the JSON is
  produced by the client, so it is expected to be the same),
- a tunnel from PulseAudio 17 or PipeWire into a PulseAudio 12.2 server, and
  `module-tunnel-sink` on PipeWire in general,
- the meaning of "attached" (see above),
- that the EDI volume and mute commands act on `audio.<room>`,
- `soundboard-volume` as built here. By hand, `pactl -s tcp:gretel
  set-sink-volume notify.hack 60%` changed the sink and the same request to
  EDI did not.

The automated tests use a shell script in place of `pactl`.
