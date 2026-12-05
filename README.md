# suite-aes67

Shared software focused on the protocol in and around the studio: audio over a network, for the
Dexter family's tools. Begun 2026-12-04 (Warren), with vkro as its first contributor.

**Nothing here is AES67 yet.** What it reads and makes is AES67-shaped: SAP announcements and RTP
packets of 24-bit audio. There is no PTP clock, and no shared crate here sends on a network;
the proof of concept's program does.

## Crates

| Crate | What |
|---|---|
| `a67-wire` | Audio on the network, as received |
| `a67-send` | Audio on the network, as sent |
| `a67-return`, in `crates/poc-return` | A proof of concept's program, not a shared crate: no tool pins it (`POC.md`) |

### a67-wire

| | |
|---|---|
| `announcement`, `Announcement`, `SAP` | a SAP packet (RFC 2974) and what of its session description is read |
| `listen_sap` | announcements heard for a while, the latest of each session from each machine |
| `header`, `Header`, `l24` | an RTP header (RFC 3550), and one 24-bit sample |
| `Count` | a stream's packets counted: lost and late by sequence number, the longest wait, each channel's peak |
| `join`, `Stream`, `Probe` | a multicast group joined, sharing its port; streams counted on a thread each |
| `Lane`, `Clock`, `Out`, `window` | one stream's samples put in place by RTP timestamp, a lost packet as silence in its place; given out as the window allows (`drain`), or up to a place at once (`drain_to`); a new SSRC taken when it's expected (`new_sender`) |

**What it reads, and what it doesn't:**

- SAP version 1, not encrypted or compressed. From a description: `o=`, `s=`, `c=IN IP4`,
  `m=audio` and `a=rtpmap:`; the other `a=` lines are kept as text. A clock it names
  (`ts-refclk`) isn't looked at.
- IPv4 only for the sockets.
- Audio is 24-bit (`L24`). `Count` and `Lane` assume it.
- `Lane` lines streams up only if their senders share a timestamp base. It can't tell whether
  they do.
- Sockets are Linux's.

```rust
use std::time::Duration;
use a67_wire::{SAP, listen_sap};

// `local` is this machine's address on the audio network.
let heard = listen_sap(SAP, local, Duration::from_secs(10), &["mix"])?;
```

### a67-send

| | |
|---|---|
| `l24`, `HIGHEST`, `LOWEST` | one 24-bit sample encoded; one beyond 24 bits is held at the end it passed |
| `Packer` | one sender's RTP packets made, each at a timestamp the caller gives |
| `Session` | one stream announced: its SAP packet (RFC 2974) and session description made, and the packet that ends it |

It has no sockets and no clock: where and when a packet goes are the caller's.

What else vkro could contribute is in `PLAN.md`.

## Using it

By GitHub address, pinned to a commit:

```toml
a67-wire = { git = "https://github.com/verkaro/suite-aes67", rev = "<commit>" }
```

While working on both, patch the address to a clone in the tool's `.cargo/config.toml`, kept out
of git:

```toml
[patch."https://github.com/verkaro/suite-aes67"]
a67-wire = { path = "../suite-aes67/crates/wire" }
```

## Building

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test                      # sockets on 127.0.0.1 only; needs no network or audio server
```

MIT.
