# Changes

What changed in an interface or a behaviour, newest first: a line for each, naming the crate and
what a tool has to do about it. Read it before moving a pin.

## 2026-12-05

- `a67-wire`: added `Lane::new_sender`, for a receiver that expects its stream's SSRC to change.
  Nothing that was there behaves differently: nothing to move.
- `a67-return` (not for pinning): `box --control`, `send --patched` and `patch`. `echo::serve`
  takes the control port's listener.
- `a67-send`: added `Session`, a stream's SAP announcement and deletion made. Nothing to move.
- `a67-return` (not for pinning): `box --name --announce`, `send --name --announce` and `list`.
  `echo::serve` takes what to announce.

## 2026-12-04

- `a67-return` (`crates/poc-return`): new, the proof of concept in `POC.md`, with `box` and
  `send`. Not published and not for pinning.
- `a67-wire`: added `Clock::begun_at` and `Clock::origin`, for a stream whose first timestamp is
  already known, and `Lane::drain_to`, which gives out everything up to a place at once. Nothing
  that was there behaves differently: nothing to move.
- `a67-send`: new. A 24-bit sample encoded (`l24`) and RTP packets made (`Packer`). A new
  crate: nothing to move from.
- `a67-wire`: new, moved from vkro's `takeup` (`VENDORED.md`). Against what it was there:
  `listen_sap` takes where to listen (`SAP`, or a test's own address); `l24` is public, and the
  one place a sample is decoded; `Lane::written_out` and `Lane::wrote` are public. Which streams
  are wanted, how one is chosen and what is written to disk stay in vkro. A new tool: nothing to
  move from.
