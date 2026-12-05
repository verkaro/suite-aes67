# CLAUDE.md

Guidance for Claude Code (claude.ai/code) in this repository.

## What this is

The Dexter family's shared software for audio over the studio network (Warren, 2026-12-04:
"shared software focused on the protocol in and around the studio"). `README.md` describes each
crate. `PLAN.md` says what could come next, and is where a session resumes, with
`CHANGES.md`. `CHANGES.md` lists what changed, for tools moving their pins. `VENDORED.md` records where
code came from. **This repository is public.**

The family's rules hold here as in its other suites: shared code only, never copied into or out
of a tool; a change to an interface or a behaviour gets a line in `CHANGES.md` in the same
commit; a suite is pushed before any tool's pin moves to it.

## Rules

- **The protocol and what's near it.** Audio measurement that isn't about the network, a deck, a
  player or a file format belongs elsewhere.
- **Public:** no address, host name or detail of anyone's studio. Examples and tests use
  documentation addresses (RFC 5737).
- **Tests open no socket to a real group,** and none to 239.255.255.255:9875, where a machine's
  own PipeWire listens.
- **A machine on its own:** nothing may need a network, a PTP grandmaster or a service to start.
- **GPL is read, never copied** (`linuxptp`, the RAVENNA ALSA driver, `aes67-linux-daemon`). The
  family is MIT.
- **Realtime:** nothing here runs on an audio thread. What is to, allocates, locks and blocks
  nothing there.
- **Crate names** start `a67-` (chosen by Claude, 2026-12-04; Warren's to change).
- Rust 2024 edition, `rust-version` 1.97. Plain, short docs and commit messages; decisions dated
  and attributed to Warren.

## Commands

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

CI runs them on every push.
