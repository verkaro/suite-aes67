# Changes

What changed in an interface or a behaviour, newest first: a line for each, naming the crate and
what a tool has to do about it. Read it before moving a pin.

## 2026-12-04

- `a67-send`: new. A 24-bit sample encoded (`l24`) and RTP packets made (`Packer`). A new
  crate: nothing to move from.
- `a67-wire`: new, moved from vkro's `takeup` (`VENDORED.md`). Against what it was there:
  `listen_sap` takes where to listen (`SAP`, or a test's own address); `l24` is public, and the
  one place a sample is decoded; `Lane::written_out` and `Lane::wrote` are public. Which streams
  are wanted, how one is chosen and what is written to disk stay in vkro. A new tool: nothing to
  move from.
