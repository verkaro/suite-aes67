# A proof of concept: a return placed by its timestamps, between two machines

Written 2026-12-04 by the family's session, at Warren's asking, before anything was built.
What is said of the network is expectation until a run says otherwise: "What was seen", at the
end, says what has been.

> "I'd ask for a POC that can be run between two networked machines, as we alread know the IR
> latency is not an issue. A sprint therefore is in order with pauses only at steps that are
> committed and not pushed." (Warren, 2026-12-04)

## The idea under test

Machine **A** plays audio from its disc and sends it to machine **B**. B processes it and sends
it back, **each packet carrying the RTP timestamp of the packet it came from**. A, reading
ahead, holds its own dry playback to those timestamps, so dry and return are heard live and in
sync, to the sample.

B has no sound card and no clock of its own: arriving packets are all that move it. So A is the
only clock, nothing is resampled, and no PTP is needed. A live microphone is another subject: it
can't be read ahead.

## What a pass means, and what it doesn't

- **By construction:** a return that arrives is in its right place, since it carries the place.
- **To be learnt:** that the audio comes back bit for bit; what is lost, late or out of order on
  a real network; **how far ahead A must read**; that none of it creeps over an hour.
- **Not tested:** AES67 conformance, PTP, multicast and the switch, PipeWire's RTP modules, other
  makers' gear, a live input, reverb.

**No convolution** (Warren, 2026-12-04: the IR's latency is known not to be an issue). B's
process is polarity inversion, so dry and return added together are silence.

## The sprint

Run the steps in order without stopping. **Each ends in a commit once `cargo fmt --check`,
`cargo clippy --all-targets -- -D warnings` and `cargo test` pass. Nothing is pushed until Warren
says** (this repository is public). Pause only at the two places marked, each after a commit.
(That is Claude's reading of Warren's "pauses only at steps that are committed and not pushed".)

| Step | Build | Passes when |
|---|---|---|
| 1 | A new crate `a67-send`: a 24-bit sample encoded, RTP packets made from frames with a timestamp the caller gives | every one of the 2^24 values comes back through `a67-wire`'s `l24`; packets read back by `header` and `Lane`, across a timestamp wrap |
| 2 | The proof's program, `crates/poc-return` (`publish = false`), binary `a67-return`: `box` and `send` | over `127.0.0.1`, synthetic noise comes back, each frame the inverse of what was sent, at its place |
| 3 | Loss, reordering, duplicates and lateness | through a test relay that does each: missing frames are silence in the right places, counted apart as lost and late |
| 4 | The measuring run and its report | the report below, from a run on loopback and one across two network namespaces if the machine allows them unprivileged (say so if not) |
| 5 | Live monitoring, written to standard output | tests read it through a pipe, in bursts and slowly: in `null`, silence but for frames counted lost or late |
| 6 | Pairing: A announces its source, B its return, naming the source | `a67-return list` shows which return is whose, from `a67-wire`'s `announcement` |
| **Pause 1** | Warren's two-machine runs, and his answer to the patchbay question | |
| 7 | Patching: B told which source to take, while running | below |
| **Pause 2** | Warren's patching run; what was learnt written here; push or not | |

## The program

- **Unicast, by address.** `box --listen ADDR:PORT` returns each packet to the address and port
  it came from. `send --to ADDR:PORT` receives on the socket it sends from. No default group, and
  nothing multicast in this proof.
- **Format:** 48 kHz, L24, 2 channels, 1 ms packets (48 frames). B keeps the timestamp and uses
  its own SSRC and sequence numbers.
- **B** echoes at once: inversion has no state, so it waits to reorder nothing. `--process
  invert` (the default) or `thru`. Inversion saturates at the one value with no opposite
  (-8388608); the comparison expects that, and `null` may show one step there.
- **A's source:** `--noise` (seeded, repeatable) or `--file` of raw signed 24-bit little-endian
  stereo at 48 kHz. Reading WAV is left out so the proof needs nothing from another suite.
- **A's pace.** Measuring: its monotonic clock, by absolute sleeps. Monitoring: **the output's
  backpressure**, so that the sound card it is piped into leads and nothing drifts against it.
- **The lead,** `--lead`, is how long after sending a frame A plays its dry copy. A return that
  isn't there by then is silence in the monitor, and counted late.
- **Monitoring** writes raw `s32` stereo to standard output, `--monitor split` (dry left, return
  right, both from the file's left channel) or `null` (dry plus return). The program opens no
  sound card.
- **Bursts.** A player takes audio in chunks, so A's loop runs in bursts and the lead must cover
  a chunk as well as the round trip. Keep the pipe small, and report the least time to spare.

## The report

Written to a new file, numbered on, never over another, and printed:

- frames sent and returned; **whether every returned frame is exactly the expected one**
- packets lost, late at this lead, reordered, duplicated
- round trip per packet, on A's clock alone: least, median, 99th, 99.9th, greatest, and the same
  for the first and last five minutes of a long run
- **the least lead that would have had nothing late**
- a verdict in plain words

B's restarting ends the run, said as such (`Lane` refuses a new SSRC), unless the run is told
B is patched (step 7).

## Rules that bite here

- This suite's `CLAUDE.md`: public; **no host name, studio address or machine's name** anywhere;
  documentation addresses (RFC 5737) in docs, `127.0.0.1` in tests.
- **Only add to `a67-wire`.** A tool is pinned to it and patched to this folder. `Lane` will
  likely want a `Clock` begun at a known timestamp (the first return may be lost), and giving out
  up to a place at a deadline, without its tenth-of-a-second wait. Existing behaviour stays.
- Every interface change gets its `CHANGES.md` line in the same commit; `README.md`'s table gets
  the new crate.
- The suite holds shared code only. `crates/poc-return` is the exception while this runs: no tool
  pins it, and where it goes after is Warren's.
- **No announcement to 239.255.255.255:9875:** a machine's PipeWire listening there may make a
  receiver of it. Step 6 announces by unicast to an address and port given on the command line.
- The pairing is a line of our own in the session description, `a=a67-return-of:` with the
  source's address and session name. AES67 has nothing for it that Claude knows of.
- Nothing new from a speaker unasked: monitoring happens only when Warren pipes it somewhere.
- **Tests:** bind `127.0.0.1:0`, so parallel tests don't meet; keep the noise within
  ±(2^23 − 1), so the null is exact; give the sender an unpaced way for tests. One over about
  5 s waits for `FAMILY_SLOW` (see that CI sets it).
- **An hour is 3.6 million packets:** hold memory bounded, send times in a ring by sequence
  number and round trips counted in bins.
- **Report files** are made with `OpenOptions::create_new`; `as-keep` is in the other suite.
- **After a change to `a67-wire`,** run vkro's `takeup` tests too, then put its `Cargo.lock`
  back.
- **`pw-cat` is never tried against Warren's PipeWire:** a private instance with a scratch
  `XDG_RUNTIME_DIR`, or the line is handed over marked untried.
- **Two namespaces:** the research's `trial-results.md`, "What a client's PipeWire joins", has
  seen it done. If it doesn't come easily, loopback is enough, and say so.
- **When built:** install the binary (below), and offer Warren a grr lesson.

## Pause 1: Warren's runs

Two wired machines, neither of them recording at the time. The sprint's session doesn't push, so
the second machine gets the binary by copy; it needs the same processor (x86-64) and a glibc of
2.34 or later. On this one:

```sh
cargo install --locked --path crates/poc-return --root ~/.local
ssh 192.0.2.2 mkdir -p .local/bin
scp ~/.local/bin/a67-return 192.0.2.2:.local/bin/
```

The commands, as built (2026-12-05). On B:

```sh
a67-return box --listen 192.0.2.2:5104
```

On A, a minute, then an hour:

```sh
a67-return send --to 192.0.2.2:5104 --noise --for 1m --lead 100ms
a67-return send --to 192.0.2.2:5104 --noise --for 1h --lead 100ms
```

Each prints its report and keeps it as `a67-return-NNN.txt` in the folder it was run from. An
interrupt (Ctrl-C) ends a run early, with its report.

Then, if he chooses to listen, with a file of his own converted into a new one:

```sh
sox --no-clobber in.wav -t raw -r 48000 -c 2 -e signed-integer -b 24 -L source.s24
a67-return send --to 192.0.2.2:5104 --file source.s24 --lead 100ms --monitor split | pw-cat --playback --raw --rate 48000 --channels 2 --format s32 --latency 20ms -
```

and the same with `--monitor null`. Both were run on 2026-12-05 into a private PipeWire with a
null sink, never into a sound card. In `split` the right side is the left inverted: on
headphones it sounds wide and odd, and on speakers the two partly cancel. To hear the two sides
in step more plainly, run the box with `--process thru` and add `--expect thru` to `send`.

To see the pairing, name both and announce to one of them, then list there while they run:

```sh
a67-return box --listen 192.0.2.2:5104 --name box --announce 192.0.2.1:5106    # on B
a67-return send --to 192.0.2.2:5104 --noise --for 1m --name noise --announce 192.0.2.1:5106    # on A
a67-return list --listen 192.0.2.1:5106                                        # on A, another terminal
```

A firewall would need UDP 5104 open on B, and 5106 on A for the list.

**What to look for:** every returned frame exact; lost and late; the least lead; the first and
last five minutes alike. By ear, in `split`, the two sides together; in `null`, silence.

**The patchbay question:** step 7 follows the servers' contract, a change naming the version it
began from. The family's code for it, `as-serve`, is in `suite-audio-libs`, and a suite
depending on a suite is open (`PLAN.md`). Use it, or a few lines of the proof's own? Claude
would write its own for the proof.

**Answered (Warren, 2026-12-05):** "as your recommendation is make it so". The proof's own.

## Step 7: patching

Two sources running from A. B is told which one to take, over a control port given on the
command line, with no restart. A change names the version it began from; a stale one is refused,
nothing changed, with who changed it, when, and what is taken now. The return is a new SSRC at
each change, and its announcement says whose it is. Passes when, on loopback: the switch happens,
the source not taken gets nothing back, and a stale change is refused. The port is for a trusted
network only, and bound to the address given.

## Pause 2: Warren's patching run

The new binary goes to B as before. The commands, as built (2026-12-05). On B:

```sh
a67-return box --listen 192.0.2.2:5104 --control 192.0.2.2:5105 --name box --announce 192.0.2.1:5106
```

On A, two sources, each in its own terminal:

```sh
a67-return send --to 192.0.2.2:5104 --noise --seed 1 --for 5m --name one --patched --announce 192.0.2.1:5106
a67-return send --to 192.0.2.2:5104 --noise --seed 2 --for 5m --name two --patched --announce 192.0.2.1:5106
```

On A, a third: look, take one, see whose return is announced, then ask for the other naming the
version from before that change, which is refused.

```sh
a67-return patch --control 192.0.2.2:5105                           # shows the version, say 4821
a67-return patch --control 192.0.2.2:5105 --take one --since 4821
a67-return list --listen 192.0.2.1:5106
a67-return patch --control 192.0.2.2:5105 --take two --since 4821   # stale
a67-return patch --control 192.0.2.2:5105 --take two --since 4822
```

A firewall would need UDP 5104 and TCP 5105 open on B, and UDP 5106 on A for the list.

**What to look for:** in each report, the takes at the times asked for, nothing wrong and
nothing missing within them, and no run ended by a switch.

## When it's done

- Write what was seen here, dated, as seen.
- `cargo check` in vkro (patched to this folder), and put its `Cargo.lock` back as it was.
- Before any push: Warren's word.

## What was seen

**2026-12-04 and 05, the sprint.** Steps 1 to 6 built and passing, to Pause 1.

**The measuring run** (step 4), release build, noise at full scale, a lead of 100 ms, a minute
each, on one machine (Linux 6.12, a PREEMPT_RT kernel; no realtime priority asked for). Round
trips in ms:

| Run | Packets back, exact | Lost, late, reordered, twice | Least | Median | 99th | 99.9th | Greatest |
|---|---|---|---|---|---|---|---|
| loopback | 60000 of 60000 | none | 0.01 | 0.02 | 0.03 | 0.05 | 4.24 |
| two network namespaces, a veth pair, made unprivileged | 60000 of 60000 | none | 0.01 | 0.02 | 0.03 | 0.05 | 0.77 |

Neither says anything of a real network: no wire, no network card, no switch. The greatest on
loopback was one trip; why isn't known. A's own sends fell at most 1.0 and 3.2 ms behind its
clock.

**Monitoring through `pw-cat`** (step 5; PipeWire 1.4.2), tried only against a private instance:
its own user, network and mount namespaces, `/dev/snd` hidden, WirePlumber's policy profile, a
null sink. Noise, `--monitor split`, a lead of 100 ms, 10 s, into
`pw-cat --playback --raw --rate 48000 --channels 2 --format s32 --latency 20ms -` (with
`--target` the null sink), the sink's monitor recorded:

- 479232 of the 480000 frames recorded, as one run: left the noise sent, sample for sample, right
  its exact inverse. The first 512 frames and the last 256 weren't in the recording; whether
  `pw-cat`, the sink or the recording dropped them isn't known.
- 10000 packets back, none lost or late; **least time to spare 61.7 ms**, so the player's chunks
  and the pipe took about 38 ms of the lead. The pipe held 4096 bytes.
- **Not seen:** a sound card, its clock leading, or anything heard.

**Pairing** (step 6). How it was decided, Claude's choices, to be changed if Warren likes:

- A sends its announcement to B as well, from the address and port its audio comes from. That is
  how B learns what a source is called. B tells the two apart by the packet's own first bytes.
- `send --name NAME [--announce ADDR:PORT]`, `box --name NAME --announce ADDR:PORT`,
  `list --listen ADDR:PORT`. The line in the return's description is
  `a=a67-return-of:<source's address> <source's session name>`.
- Announced each second, far oftener than SAP's usual, and ended with a deletion. A source with
  no name has no return announced.

**Added in the sprint, not in the plan:** a monitoring output that takes audio more than twice
as fast as it plays ends the run. Seen with `| cat >/dev/null`: with nothing to set a pace, A
sent about 130,000 packets a second to the box. With the ceiling that run ended after 2099
packets.

**The commands above, as installed** (2026-12-05), a file converted by `sox` from synthetic
sound, 6 s, into the same private PipeWire: in `split` the sink's monitor held the source on the
left, sample for sample, and its inverse on the right (287232 of 288000 frames recorded, again
without the first 512 and the last 256); in `null` it held nothing but silence. 6000 packets
back each time, none lost or late, least time to spare 64 ms at a lead of 100 ms.

**Eleven minutes, paired** (2026-12-05, the installed binary), across the two namespaces, a lead
of 100 ms, with `box --name box --announce` and `send --name noise --announce`: `list` showed
`noise` and under it its return `box`. All 660000 packets back and exact; none lost, late,
reordered or duplicated; the box skipped over none. A's own sends fell at most 3.9 ms behind.

| Round trip, ms | Packets | Least | Median | 99th | 99.9th | Greatest |
|---|---|---|---|---|---|---|
| whole run | 660000 | 0.01 | 0.02 | 0.02 | 0.03 | 4.83 |
| first five minutes | 300000 | 0.01 | 0.02 | 0.02 | 0.04 | 4.83 |
| last five minutes | 300000 | 0.01 | 0.02 | 0.02 | 0.03 | 0.86 |

**Not tried by the sprint:** an hour, two real machines, a sound card, and anything by ear.

**Elsewhere:** vkro's `cargo check` and `takeup` tests pass against this suite, its `Cargo.lock`
put back as it was. Nothing is pushed.

**Two machines, over Wi-Fi** (2026-12-05, Warren's run; Wi-Fi on the path, by his word, so not
the wired run Pause 1 asks for). Noise at full scale, a lead of 100 ms, a minute. All 60000
packets back and exact; none lost, late, reordered or duplicated; the box skipped over none.
A's own sends fell at most 0.25 ms behind.

| Round trip, ms | Packets | Least | Median | 99th | 99.9th | Greatest |
|---|---|---|---|---|---|---|
| whole run | 60000 | 1.57 | 3.25 | 10.82 | 19.61 | 44.92 |

The least lead with nothing late was 44.93 ms, so 100 ms left 55 ms to spare. It says nothing
yet of an hour, of a wired network, or of anything by ear. The wired run is for another day.

## Patching: step 7

How it was decided, Claude's choices, to be changed if Warren likes:

- Without `--control` the box returns every source, as before. With it, it takes nothing until
  told, and one source at a time; there is no taking nothing again short of starting the box
  again.
- The port is TCP, one question to a connection: `who USER@HOST`, which only claims, then `look`
  or `take NAME since VERSION`. Without a `who` a client may only look. Whoever can reach the
  port may change: there is no list of who may. Of the servers' contract it takes the revision
  rule and `who`, and no more (no first message, no presence).
- A source is taken by name, and held by the address and port its audio comes from. A `send`
  started again has a new port, so it has to be taken again; the box says that what it takes
  "isn't heard now". Two sources of one name are refused.
- The version starts at a new four-figure number each time the box does, so that one from before
  a restart is stale.
- `send --patched` is how A expects it: a new SSRC is then a new take, placed by A's own clock,
  and the run goes on. Without it, a source taken a second time ends its run, as B starting
  again would. `a67-wire` gained `Lane::new_sender` for this.
- A packet with no return outside the takes was not taken, or was lost at the edge of one: A
  can't tell which. The report says how many, and holds only what is missing within a take to
  be lost.


**Patching, on loopback** (2026-12-05): the tests have two sources and a box with a control
port. Nothing comes back until one is taken; one, then the other, then the first again are
taken with both runs going; the source not taken gets nothing; each take has its own SSRC; a
change from an old version is refused with who made the last one, when, and what is taken now,
and nothing changes; the return announced is that of the source taken.

**Patching, across the two namespaces** (2026-12-05), release build, noise, a lead of 100 ms,
two sources of 16 s: `one` taken at about 2 s, `two` at about 5 s (after a stale take of it was
refused), `one` again at about 8 s. `list` showed a return under the source taken and none
under the other. `one` had 10897 of its 16000 packets back in two takes, `two` 3042 in one; all
exact, none late, none missing within a take; the box skipped over none.

**Twenty changes with returns out of order** (2026-12-05), the same with `netem` delaying what B
sent by 8 ms, give or take 6, two sources of 25 s changed over each second: ten takes each,
neither run ended by a switch, all exact, none late or missing within a take. Round trips from
2.0 to 14.6 ms; 6627 and 8023 returns came back after a later one had. This was before the
last small change to the box, which now opens both ports before it says it is listening.

**Found by a test, and put right before that run:** a return from before a switch, arriving
after the first one from after it, would have ended the run at the next packet.

**Not tried:** patching between two real machines, or by ear.

**Pushed, and the program stays here** (Warren, 2026-12-05), before the patching run: asked
whether this suite was the place for it, Claude recommended a repository of its own, so that the
public history would never carry it, at the cost of more work. Warren: "if its less work and
reasonable push it." So `crates/poc-return` stays, still not for pinning.
