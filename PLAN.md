# Plan

## Where we left off (2026-12-05)

**The proof of concept (`POC.md`): all seven steps built and pushed, CI passing** (`4505d2e`).
`a67-return` stays in this suite, still not for pinning (Warren, 2026-12-05). vkro pins
`a67-wire` at `7fad70b`; nothing since asks it to move.

| Run | Where it stands |
|---|---|
| a minute and eleven minutes, on one machine and across two network namespaces | passed |
| patching, on loopback and across the namespaces | passed |
| a minute between two machines, with Wi-Fi on the path | passed: all 60000 packets exact, round trip 3.25 ms at the median, 44.92 at the greatest |
| **patching between two machines** (Pause 2) | **to do** |
| **an hour between two machines** (Pause 1) | **to do** |
| **the same, wired** (Pause 1) | **to do**, on a day when the wired path can be set up |
| **listening,** `split` and `null` into a real sound card (Pause 1) | **to do**, if Warren chooses |
| **two wired machines locked to one PTP clock** | **to do**, before anything new is built |

### Next: Warren's runs

1. **The second machine gets the new binary.** The one it was given for the Wi-Fi minute can't
   patch. With no box running on it, copy `~/.local/bin/a67-return` there again (`POC.md`,
   "Pause 1").
2. **The patching run:** the commands are in `POC.md`, "Pause 2". The second machine needs UDP
   5104 and TCP 5105 open, the first UDP 5106 for the list. Look for: neither run ended by a
   switch, nothing wrong, nothing missing within a take, and the stale change refused. "No
   return" outside the takes is mostly the time a source wasn't taken.
3. **The hour:** `send ... --noise --for 1h --lead 100ms` against a box without `--control`.
   Look at the first and last five minutes.
4. **Listening,** if wanted: `POC.md`, "Pause 1". Over Wi-Fi, try `--lead 250ms` (Claude's
   suggestion: the minute's slowest return took 45 ms, and a player took about 38 ms of the
   lead in the private trial).

### The PTP test, before anything new is built

AES67 requires a PTP clock (IEEE 1588-2008), and nothing here has one: the proof was built
round the one case that needs none, a box with no converter. **The question:** do two of these
machines lock to one PTP clock, and how closely, with `linuxptp` run as it comes? We run it and
write none of it; it is GPL.

**Needs:** two machines whose network ports timestamp in hardware, a wired path between them
with no Wi-Fi anywhere on it (the wired run's path, so the two can go on one day), and Warren,
since it takes root. Install while both can still reach a package server.

On each, `IFACE` being the port on that path, which needs an IPv4 address:

```sh
sudo apt install linuxptp ethtool
ethtool -T IFACE                 # hardware-transmit and hardware-receive, and a clock's number
sudo ptp4l -i IFACE -m | tee ~/ptp-$(date +%Y%m%d-%H%M%S).log
```

One takes the grandmaster's role and says so; the other prints its `master offset` in
nanoseconds, with `s2` once it holds. As given, `ptp4l` uses the port's hardware timestamps and
adjusts the port's clock, not the system's. Leave out `-S`: with software timestamps it is the
system's clock it moves. A firewall would need UDP 319 and 320. Anything else on that network
that speaks this version of PTP joins the same election.

**A pass, Claude's proposal:** after settling, the offset stays well under one sample at 48 kHz
(20.8 us) for an hour. What these ports and this path will do isn't known.

**If it passes,** next in the code: audio timestamps taken from PTP time, each description
naming its clock (`ts-refclk`, `mediaclk`), and receivers checking it. A sound card following
that clock is a later question.

### Then, in a session

- Read the reports and write what was seen into `POC.md`, dated, as seen, saying whether Wi-Fi
  was on the path.
- With the patching run in, write what was learnt (Pause 2). Commit; push on Warren's word.
- A change to `a67-wire` also runs vkro's `takeup` tests, and puts its `Cargo.lock` back.

### Not tried

Patching between two machines, an hour, a wired network, PTP, a sound card, anything by ear.

### Talked through since, nothing decided or briefed

- **A box that convolves many tracks:** playback waits a moment and then runs in sync, and the
  sending machine is spared the work. Wanted first: how much it can do alone with the same wait
  allowed, and what plays the multitrack, which has to be told the delay.
- **More than that box** (Warren, 2026-12-05: MIDI rendered to audio over the network, a patch
  bay to analogue processing, mixing, network speakers; it "requires a baseline of conformity,
  not work arounds"). Most of these have a converter at the far end, so PTP belongs in the
  baseline. A short document of what every box honours, each line marked standard, ours or
  unknown and checked against the standards themselves, was offered and is not written.

### Open, none of it holding the runs up

- Step 7's choices, Claude's, in `POC.md`, "Patching: step 7": no taking nothing again without
  starting the box again; a source started again has to be taken again; whoever reaches the
  control port may change what is taken.
- The crates' `a67-` names, chosen by Claude.
- A grr lesson was offered at the end of the sprint, and not asked for.
- "Questions for Warren", below.
- Bringing this suite into the family (`family.sh` doesn't know it) is already a handoff to a
  family session, in the family's `HANDOFFS.md`.

## What vkro could still contribute

Written 2026-12-04, at Warren's asking, from vkro's code at `b954f15`. **All of it is optional,
and nothing here is decided.** vkro is a private tool of the family; its paths are given as
`VENDORED.md` gives them.

## Already here

`a67-wire` (moved 2026-12-04): SAP announcements and RTP packets read and counted, a multicast
group joined, and one stream's samples put in place by timestamp.

## Ready: pure code, with tests

| What | In vkro | Needs | Stays in vkro | Who else would use it |
|---|---|---|---|---|
| **A round trip through a loop,** to a fraction of a frame: noise bursts made, and each input searched for each by FFT (`fft`, `spectrum`, `find_burst`, `bursts`, `sample`, `rep_len`, `duration`, `rms`, `db`, `analyse`, `Input`, `Path`); 4 tests | `crates/capstan/src/measure.rs` | `std` | the check's log and when one is due, which read the machine (`When`, `log_line`, `summary`, `due`, `engine`, `usb`) | anything that sends audio out and takes it back; Dexter, whose code it came from |
| **How far one signal is after another,** window by window over a long recording, and whether that holds (`Samples`, `measure`, `constant`, and their `corr` and `best`); 4 tests | `crates/takeup/src/measure.rs` | `std` | reading a take's files, printing, and the gap finder, which notches one test tone | a latency balancer's trim per source |
| **Streams chosen from what's announced:** by session name, from one server of several, refused with why when the format or channels aren't what's wanted (`choose`); 3 tests | `crates/takeup/src/probe.rs` | `a67-wire` | which sessions are wanted, and the wording that names a command's option; the refusal would become a type | any receiver |
| **A received stream's ports found** in a PipeWire graph by session name, a sender's `monitor_` ports left out (`stream`); tested | `crates/capstan/src/listen.rs` | `std` | what to listen to, and the sound card's side, which shares two small helpers with it | any client that links what it receives |

## Small, but without tests

| What | In vkro | Note |
|---|---|---|
| **The network interface to use:** the default route's, whether it's up or wireless, its IPv4 address (`default_interface`, `interface_up`, `wireless`, `ipv4`) | `crates/takeup/src/sys.rs` | Linux. `ipv4` runs `ip`. `a67-wire`'s sockets want the address, so every caller needs this |

## Wants design first, not a move

| What | In vkro | The question |
|---|---|---|
| **Writing PipeWire's RTP configs:** a receiver's, for all streams, some or none; a mono sender and receiver for talkback | `crates/takeup/src/sys.rs` (`Receive`, `conf_text`), `crates/takeup/conf/`, `contrib/` | A writer from values, or templates as now? The files carry one studio's addresses and names, which stay out of here |
| **The track senders' config** | not in vkro: the research's `docs/trial-config/rtp-send.conf` | The same writer's other half |
| **Recording streams to files** as sent, with no audio server: all begun together, ended together, gaps noted (`run`) | `crates/takeup/src/netrec.rs` | The ordering of streams is tangled with the files; the files want `suite-audio-libs`'s `as-wav` |

**Findings a writer must keep** (PipeWire 1.4.2):

- To receive only some streams, narrow `stream.rules`. Never leave them out: by the SAP module's
  manual, with none it makes a receiver for every announced stream. To receive nothing, don't
  load the module.
- A receiver joins its stream's group only once something is linked to it, and stays joined
  after unlinking until PipeWire restarts (seen 2026-12-04, between private instances).
- Streams can only be lined up by timestamp if their senders share a base: `sess.ts-offset = 0`,
  where the default is random.

## Probably `suite-audio-libs`, not here

| What | In vkro | Why there |
|---|---|---|
| One JACK client that plays and records on one timeline | `crates/capstan-deck` | Audio, not protocol; on `as-jack-client`, and it takes `capstan-player` with it |
| JACK clients of any number of outputs, and of inputs | `crates/capstan-player`, `crates/capstan-capture` | The same |

## Not in vkro, so not on offer

A PTP clock; sending (PipeWire does it); announcing, or writing a session description; reading
the clock a description names; RTCP; any encoding but `L24`; IPv6.

## Questions for Warren

- **The measurement code:** here, widening this suite from the protocol to what's near it, or
  `suite-audio-libs`? Dexter's use of the round trip argues for the latter; the balancer for
  here.
- **Two correlators.** The round trip searches by FFT for a known burst; the offset tracker
  correlates windows of any two signals. With both moved there would also be two `db`s with
  different floors (the round trip's stops at -200, the tracker's goes to -inf; vkro's `dbfs` is
  a third), and two `MATCH`es meaning different things (0.3 for a burst, 0.5 for a window, the
  latter in `takeup`'s file). The family keeps one of each thing: make them one, or say why
  they're two?
- **A suite that depends on a suite:** may this one use `suite-audio-libs` (`as-wav`)? None of
  the family's suites does that yet.
- **Dexter** would take a moved round trip in its own session, by a handoff.

## Moving one in

As the first: the code and its tests move, they aren't copied; the module says where from and
when; `VENDORED.md`, `CHANGES.md` and `README.md` get their lines; this suite is pushed before
vkro pins it.
