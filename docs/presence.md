# Presence

Who is in the subraum: log in, log out, announce an ETA and list who is there.
The commands go to EDI over AMQP, like the Soundboard and Pizzamat
integrations. Presence is part of the default-enabled `user` build feature.

> [!WARNING]
> **Login and logout are loud.** EDI announces each one in the room: a
> text-to-speech greeting, a chat message and per-user scripts. That is the
> point of logging in, but it also happens when a script, a test or an
> automatic option does it. `tui --auto-login` and `tui --auto-logout` trigger
> these announcements **without asking**, every time the TUI starts or exits.
> Both are off by default; turn them on only if you want to be announced.

## Your name

EDI books a login on the name it is sent, so the name is your identity:

```sh
subraumctl --user alice presence login
export SUBRAUMCTL_USER=alice        # or set it once
```

`login`, `logout`, `eta` and `uneta` refuse to run without `--user` or
`SUBRAUMCTL_USER`; `list` always works. The name is sent exactly as given.
EDI compares names case-sensitively, so `Alice` and `alice` are two people.

EDI's greeting scripts only run for names made of ASCII letters, digits,
spaces, `.` and `-`. Any other name still logs in, with a warning that the
scripts will not run for it.

## Usage

```sh
subraumctl --user alice tui --view presence
# Offline preview without network access:
subraumctl --dry-run --user alice tui --view presence --no-connect
```

The **Presence** tab shows who is logged in and since when, and who announced
an ETA.

- **↑/↓** select an action, **Enter** runs it: Login, Logout, Set ETA, Remove
  ETA, Refresh. **l**, **o**, **e** and **u** run the first four directly,
  **r** refreshes.
- **Login** and **Logout** are announced in the room. In safe mode, which is
  active by default, a confirmation appears first, with **Cancel** preselected.
  The tab says so at the bottom.
- **Set ETA** opens a text field: type a time of day and press **Enter**;
  **Esc** cancels. In the field `q`, `r` etc. count as text. ETAs and the list
  are not confirmed.
- **PgUp/PgDn** scroll the list.

The list is read when the tab is first opened, after one of your own commands,
and on **r**. There is no polling. At most one request is active at a time and
nothing is retried. `--no-connect` disables the automatic read and auto-login;
explicit actions still work. `--dry-run` prevents all AMQP access.

When EDI's reply carries no usable list data, the tab shows EDI's own text
instead of the table.

### Auto-login and auto-logout

| Option | Environment | Effect |
|---|---|---|
| `tui --auto-login` | `SUBRAUMCTL_AUTO_LOGIN=true` | sends `login` once when the TUI starts |
| `tui --auto-logout` | `SUBRAUMCTL_AUTO_LOGOUT=true` | sends `logout` when the TUI exits |

Both are **off by default** and independent of each other. Read the warning
at the top before enabling them: neither asks for confirmation, in safe mode
or otherwise.

Auto-logout only logs out what this run of subraumctl logged in:

- Auto-login answered "Hi!": you are logged out on exit.
- Auto-login answered "Already logged in!", because you logged in another
  way before: you stay logged in.
- Auto-login is off: you are logged out on exit only if you logged in from
  the Presence tab during this session.
- You already logged out from the tab: nothing is sent.
- The login was still unanswered or failed: nothing is sent, and a note says
  so when a login was pending.

The logout on exit waits at most three seconds for EDI, so quitting never
hangs. Its outcome is printed to stderr after the terminal is restored. It
runs when the TUI is quit normally (`Q`, `q`, Ctrl+C) and when it is ended by
`SIGINT`, `SIGTERM` or `SIGHUP`, for example when the terminal window is
closed. It does not run after `SIGKILL` or when the computer suspends or
loses power.

Both options need a configured name. Without one the status line says so once
and nothing is sent. With `--no-connect`, auto-login is skipped.

Changing `user` on the [Settings tab](config.md#options-that-apply-at-once)
changes the name of the running TUI, unless this run has logged you in and not
out again: the automatic logout must go to the name that was logged in. Log
out first, or apply the new name by a restart.

With [network detection](network.md) on, auto-login waits for the first
answer of the check and is skipped unless it says `present`: this computer
uses the subraum's router or is on the subraum's WiFi. Reaching the services
is not enough, so starting the TUI at home, also through a VPN, does not
announce you in the room. Logging in from the Presence
tab still works anywhere. With detection off or not built in, auto-login is
sent without this check.

## Command line

```sh
subraumctl presence list            # alias: ul
subraumctl --user alice presence login
subraumctl --user alice presence eta 18:30
subraumctl --user alice presence uneta
subraumctl --user alice presence logout
subraumctl --json presence list
subraumctl --dry-run --user alice presence login
```

`eta` takes a time of day as `HHMM`, `HH:MM`, `HH:MM:SS` or `HHMMSS` (24
hours); it is checked before anything is sent. EDI moves a time that has
already passed today to tomorrow, and ignores the ETA of a user who is logged
in. An ETA that EDI did not take is an error (exit status 1).

`login`, `logout`, `eta` and `uneta` print EDI's reply. With `--json`:

```json
{"command":"login","user":"alice","outcome":"logged_in","message":"Hi!"}
```

| Command | `outcome` |
|---|---|
| `login` | `logged_in`, `already_logged_in` |
| `logout` | `logged_out`, `not_logged_in` |
| `eta` | `eta_set` (`ignored_logged_in` and `rejected` are errors) |
| `uneta` | `eta_removed`, `no_eta` |

`outcome` is `unknown` when EDI answered with a text subraumctl does not know;
`message` always has the text. The commands do not ask for confirmation.

`list` prints who is logged in and the ETAs, in local time. With `--json`:

```json
{"users":[{"user":"alice","logged_in":true,"logged_in_since":null,"eta":null,"eta_text":null},
          {"user":"bob","logged_in":false,"logged_in_since":null,"eta":null,"eta_text":"18:30"}],
 "message":"alice: logged in\nbob: 18:30"}
```

| Field | Meaning |
|---|---|
| `logged_in` | whether the user is logged in |
| `logged_in_since` | the login time; `null` when the user is not logged in or EDI did not say since when |
| `eta` | the ETA as a time; `null` without an ETA or when EDI gave it as text only |
| `eta_text` | the ETA as EDI wrote it, when it gave no time: `18:30`, `tomorrow 09:00`, `Mon, 2026-01-05 18:00` in the subraum's local time, or the quoted text the user set |

Times are RFC 3339 in UTC. The EDI service running in the subraum answers
with text only, so there `logged_in_since` and `eta` are always `null`: use
`logged_in` and `eta_text`. A user has an ETA when `eta` or `eta_text` is set.
Logged-in users come first. `users` is `null` when the reply had no list data
and its text could not be read as a list; `message` is EDI's own text and is
then all there is.

`--dry-run` shows the command in the [shared dry-run format](cli.md#dry-runs)
without connecting. The options `--presence-amqp-url` and `--presence-timeout`
follow the command: `subraumctl presence --presence-timeout 5 list`.

## Connection

| Option | Environment | Default |
|---|---|---|
| `--presence-amqp-url` | `SUBRAUMCTL_PRESENCE_AMQP_URL` | `amqp://amqp.subraum.c3pb.de:5672/%2f` |
| `--presence-timeout` | `SUBRAUMCTL_PRESENCE_TIMEOUT` | 15 seconds (1–120) |
| `--user` (global) | `SUBRAUMCTL_USER` | none; `list` is sent as `subraumctl` |

These settings are independent of the MQTT broker and of the other EDI
endpoints. The timeout covers connecting, publishing and the reply together.

## MCP

The MCP server has one presence tool, `presence_list`, in the config group
`presence` (default `r`). It returns the same object as `--json presence
list`. There are no login, logout or ETA tools, and `presence = "w"` adds
none. Set `presence = "x"` if an agent should not see who is in the space. See
[MCP server usage and permissions](mcp.md).

## EDI protocol

Exchange `cmd`, routing key `login`, `logout`, `ul`, `eta` or `uneta`:

```json
{"cmd":"eta","args":"18:30","user":"alice","src":"subraumctl.recv.<private-queue>","dst":null}
```

`args` is `null` for every command but `eta`. Before publishing, a private
exclusive auto-delete queue is bound to exchange `msg`. The reply address
replaces `recv` with `send`. Replies are matched by exchange and routing key,
not by the JSON field `user`. At most 64 KiB per reply are accepted.

Every command is answered with a text in `msg`. The outcome is read from it:

| Command | Reply text | Outcome |
|---|---|---|
| `login` | `Hi!` | logged in |
| `login` | `Already logged in!` | already logged in |
| `logout` | `Cya. You subraumed for <N> mins` | logged out |
| `logout` | `Hmm, you are not logged in. So, no logout ;)` | not logged in |
| `eta` | `Cya in <N> minutes` | ETA set |
| `eta` | `Logged in. I'll ignore that ETA :P` | ignored |
| `eta` | `Hmpf. "<text>" isn't a valid ETA` | rejected |
| `uneta` | `Schade :(` | ETA removed |
| `uneta` | `No ETA set :P` | no ETA |

Any other text is reported as it is, with the outcome `unknown`.

The `ul` reply can also carry `data`, an object from user name to
`{"ts": <login time or null>, "eta": <time or null>}`; users who logged out
are `null`. Times are read as ISO 8601 with a zone (`2026-12-30T17:05:00Z`)
or as Unix milliseconds.

When `data` is missing or has any other shape, the list is read from the
text. The service that sends no `data` writes one line per user,
`<user>: <flags>`, where the flags are `logged in`, an ETA, or both joined by
`, `. An ETA is a time (`18:30`, `tomorrow 09:00`, `yesterday 23:10`,
`Mon, 2026-01-05 18:00`, the last also with ` (in the past)`) or
`ETA "<text>"` for a text the user set; `No ETAs or logins :(` is the empty
list. The times are in the service's local time and are passed on as text,
not converted. If any line does not fit, or fits in two ways (a name or a
quoted text may contain `: `), only the text is shown: nothing is guessed from
half a list.

After a timeout that follows the publish, the command may already have been
executed, so nothing is repeated automatically. Check with `presence list`.

## Tests

Tests cover EDI payloads, the refusal without a name, ETA validation, reply
decoding including malformed `data`, dry runs without network, safe-mode
confirmation, the auto-logout rule, the bounded logout on exit, the MCP tool
and rendering at 80x24. The protocol tests use synthetic replies. No test
contacts the presence service: a login there would be announced in the room.
