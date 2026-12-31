# Self-update

A `subraumctl` binary from a release archive can replace itself with the
binary of a newer release. The updater is the Cargo feature `self-update`. It
is not part of the default features and is not built into the Nix package: a
build without it has no `update` command, no `--update-check` and never
contacts GitHub.

Every commit on `master` is published as a prerelease, and the version is the
package version followed by the commit (`0.1.0-g7291030abcde`). There is no
stable channel and versions cannot be ordered, so **newer** means: the release
that was published last has a different version than the running build. A
build made from a local checkout is not among the releases; `subraumctl` then
says so, because that build may well be ahead of the last release.

## Commands

```sh
subraumctl update --check   # report only
subraumctl update           # report, ask, then install
subraumctl update --yes     # install without asking
```

| Command | What it does |
|---|---|
| `update --check` | Reports the running version, the release published last and whether it can be installed. Changes nothing. |
| `update` | The same; when an update can be installed and both stdin and stdout are terminals, asks `Install <version> now? [y/N]`. Without a terminal (or with `--json` or `--quiet`) it only reports. |
| `update --yes` | Installs without asking. |

After an update the command prints where the new version was installed. It
takes effect the next time `subraumctl` is started; a running TUI or MCP
server keeps running the old version.

`--update-repo <OWNER/NAME>` (`SUBRAUMCTL_UPDATE_REPO`) selects another GitHub
repository, for example a fork with its own releases. The default is
`matthiasbeyer/subraumctl`.

`--json` prints one object; `updated` is `true` after an install:

```json
{"current":"0.1.0-g7291030abcde","current_is_release":true,"latest":"0.1.0-g0123456789ab","published_at":"2026-01-02T00:00:00Z","update_available":true,"can_self_update":true,"refusal":null,"updated":false}
```

`latest` and `published_at` are `null` when the repository has no releases;
`refusal` is the reason from the table below when `can_self_update` is `false`.

`--dry-run` prints the one request a check starts with and contacts nothing.
Which files an update downloads is only known from the answer:

```text
dry-run: http GET https://api.github.com/repos/matthiasbeyer/subraumctl/releases?per_page=10
```

The command exits with status 1 when GitHub cannot be reached or answers with
an error, and when `update` (without `--check`) is run on a build that cannot
update itself.

## When checks happen

- When you run `subraumctl update`.
- When you press **u** on the TUI's System tab.
- Once when the TUI starts, only if you start it with `tui --update-check` or
  set `SUBRAUMCTL_UPDATE_CHECK=1`. This is off by default.

No other command contacts GitHub, and neither does the MCP server.

The start check runs in the background and does not delay the TUI. It gives up
after five seconds, says nothing when it fails (for example offline) and runs
at most once in 24 hours; a failed check is tried again at the next start. With
`--dry-run` it does not run.

## In the TUI

The **System** tab shows the running version with its target and variant, the
result of the last check with its age, and whether this build can update
itself. **u** checks now.

When a check finds a release, a popup offers:

| Choice | Key | Effect |
|---|---|---|
| Update | `u` | Download, verify and install the release |
| Later | `l`, `Esc`, `q` | Nothing; the release is offered again by the next check |
| Skip this version | `s` | The start check no longer offers this version. A check you start with **u** still shows it, and a later release is offered again. |

**Update** is missing when the build cannot update itself; the popup then
gives the reason. After an update the TUI asks whether to restart. **Restart**
restores the terminal and starts the new binary with the arguments and
environment the TUI was started with; otherwise the new version runs from the
next start.

A restart is an exit followed by a start. Audio tunnels of this run are
removed, and with `--auto-logout` and `--auto-login` you are logged out and in
again, which the room hears; choose **Cancel** and restart later to avoid it.
The Settings tab restarts the same way to apply edited options, see
[Applying by restart](config.md#applying-by-restart); it runs the executable
the TUI was started from, the restart after an update the installed one.
The offer and the restart question never open while you type into a field;
the status line says that an update is available instead.

## What an update does

1. Downloads `SHA256SUMS` and the archive
   `subraumctl-<version>-<target>-<variant>.tar.gz` of the release, for the
   target and variant the running binary was built for.
2. Compares the archive's SHA-256 with its line in `SHA256SUMS`. On a mismatch
   nothing is written.
3. Takes the single file `subraumctl-<version>-<target>-<variant>/subraumctl`
   from the archive. An archive with an entry outside that directory, with a
   link or a special file, without the binary or with a file that is not an
   ELF executable is rejected as a whole.
4. Writes the new binary next to the running executable (symlinks resolved),
   gives it the permissions of the old one, syncs it to disk and renames it
   over the old one.

The executable on disk is always either the complete old binary or the
complete new one. Any failure leaves the old one in place and removes the
temporary file `.subraumctl.update-<pid>`. Only a killed process can leave
that file behind; it is safe to delete.

There is no rollback and the old binary is not kept. Releases are not signed:
the checksum protects against a damaged or exchanged download, not against a
compromised GitHub repository, because `SHA256SUMS` comes from the same
release.

Only `subraumctl` itself is replaced. Other files next to it are left alone.

## When self-update is refused

These are detected before anything is downloaded. `update --check` and the
TUI still report available releases in all of these cases.

| Message | Why | What to do |
|---|---|---|
| `this is not a release build, so no release archive matches it` | The binary was not built by the release workflow (a `cargo build`, a distribution package). It does not know which archive it corresponds to. | Update it the way it was installed |
| `<path> is managed by Nix; update through your flake or profile` | The executable is in `/nix/store`, which is read-only and owned by Nix. | `nix flake update` / `nix profile upgrade` |
| `<path> is not writable (system package or read-only image?)` | The executable or its directory cannot be written by this user: a system-wide installation, a read-only file system. | Update as the owner, or the way it was installed |
| `release <version> has no asset <name>` | The release has no archive for this target and variant, or no `SHA256SUMS`. | Download a variant that exists from the Releases page |
| `the running executable could not be found on disk` | The file was deleted or replaced while running. | Start the installed binary again |

## What is contacted

Only GitHub, only over HTTPS, and only when a check or update runs:

| Request | Purpose |
|---|---|
| `GET https://api.github.com/repos/<owner>/<name>/releases?per_page=10` | The latest releases with their assets |
| `GET https://api.github.com/repos/<owner>/<name>/releases/tags/v<running version>` | Only when the running version is not among those ten: is it a release at all? |
| `GET` of the two asset URLs of the release (`github.com/…/releases/download/…`, redirected to GitHub's file storage) | `SHA256SUMS` and the archive, only for an update |

Requests are anonymous: no token, no cookies and nothing about the user or the
machine. The `User-Agent` is the fixed text
`subraumctl-self-update (https://github.com/matthiasbeyer/subraumctl)`. GitHub
sees what every HTTP request reveals (the IP address) and, in the second
request, the running version. Anonymous API requests are limited by GitHub to
60 per hour and address; beyond that a check fails with `GitHub returned HTTP
403`.

Redirects to plain HTTP are refused. A check waits at most 15 seconds per
request (5 at TUI start), the archive download at most 10 minutes. Answers are
limited to 4 MiB of release list, 1 MiB of checksums and 256 MiB of archive.
Proxy settings from the environment (`HTTPS_PROXY`) are honoured. `-v` logs the
URL of a failed request.

## State file

`$XDG_STATE_HOME/subraumctl/update.json`, or
`~/.local/state/subraumctl/update.json` when `XDG_STATE_HOME` is not set:

```json
{"last_check_unix":1798649956,"latest_version":"0.1.0-g0123456789ab","skipped_version":null}
```

| Field | Meaning |
|---|---|
| `last_check_unix` | Time of the last successful check. The start check runs again 24 hours later. |
| `latest_version` | The release that check found; shown on the System tab |
| `skipped_version` | The version chosen with **Skip this version** |

Every successful check writes it, including `subraumctl update`. Delete the
file to forget a skipped version or to let the next TUI start check again. A
missing, unreadable or unwritable file is not an error: the check simply runs.

## Building with self-update

```sh
SUBRAUMCTL_VARIANT=default cargo build --release --features self-update
```

`SUBRAUMCTL_VARIANT` names the release variant (`none`, `default`, `desktop`
or `full`) and is compiled in together with the target triple; they select the
archive an update downloads. Without the variable the build has the commands
but refuses to install anything.
