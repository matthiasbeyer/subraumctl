# AGENTS.md

## Required checks

Before finishing any change, run:

```sh
nix fmt
nix flake check
```

`nix flake check` must pass. Do not report a change as complete while this
check fails.

The flake check covers builds, tests, Clippy with `-D warnings`, all feature
combinations, and the `treefmt` formatting check.
