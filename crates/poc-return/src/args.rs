//! The command line.

use std::io::Write;
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, UdpSocket};
use std::path::{Path, PathBuf};
use std::time::Duration;

use a67_return::audio::Process;
use a67_return::echo::Announcing;
use a67_return::monitor::Monitor;
use a67_return::send::{Ended, Pace, Plan, send};
use a67_return::source::{QUIET, Source};
use a67_return::{echo, pairing, patch, report, sys};

const HELP: &str = "\
a67-return: a return placed by its timestamps (a proof of concept, POC.md)

  a67-return box --listen ADDR:PORT [--process invert|thru] [--name NAME --announce ADDR:PORT]
                 [--control ADDR:PORT]
      B: sends each packet back to where it came from, at its own timestamp, until interrupted.
      With --announce it announces there each return whose source has a name, as NAME.
      With --control it takes nothing until told there, and then one source at a time.

  a67-return send --to ADDR:PORT (--noise [--seed N] | --file PATH)
                  [--for TIME] [--lead TIME] [--expect invert|thru] [--reports DIR]
                  [--monitor split|null] [--name NAME [--announce ADDR:PORT]] [--patched]
      A: sends audio to the box and holds it against what comes back, until --for, the file's
      end or an interrupt. --lead is how long after sending a frame A plays its dry copy
      (100ms). --file is raw signed 24-bit little-endian stereo at 48 kHz. The report is
      printed, and kept in a new file in --reports (here).
      --monitor writes raw s32 stereo at 48 kHz to standard output, which must be a pipe: its
      reader sets the pace (one that takes audio at over twice its speed ends the run), and the
      report goes to standard error. split: dry left, return
      right, both from the left channel. null: dry and return added. Noise is then -30 dBFS.
      --name tells the box what the source is called; --announce announces it there as well.
      --patched: the box has a control port, and may take this source and drop it.

  a67-return patch --control ADDR:PORT [--take NAME --since VERSION]
      Looks at what the box takes, or changes it, naming the version the change began from.

  a67-return list --listen ADDR:PORT [--for TIME]
      Listens there for announcements (3s), and shows which return is whose.

Times: 100ms, 30s, 1m, 1h. Unicast IPv4 only, for a network you trust.";

#[derive(Debug)]
pub enum Command {
    Help,
    Box {
        listen: SocketAddrV4,
        process: Process,
        announce: Option<Announcing>,
        control: Option<SocketAddrV4>,
    },
    Patch {
        control: SocketAddrV4,
        take: Option<(String, u64)>,
    },
    Send {
        plan: Plan,
        source: Given,
        reports: PathBuf,
        monitor: Option<Monitor>,
    },
    List {
        listen: SocketAddrV4,
        long: Duration,
    },
}

#[derive(Debug)]
pub enum Given {
    Noise { seed: u64 },
    File(PathBuf),
}

/// The options after a command, each taken once; what's left over is refused.
struct Options(Vec<String>);

impl Options {
    fn flag(&mut self, name: &str) -> bool {
        let at = self.0.iter().position(|a| a == name);
        at.map(|i| self.0.remove(i)).is_some()
    }

    fn value(&mut self, name: &str) -> Result<Option<String>, String> {
        let Some(i) = self.0.iter().position(|a| a == name) else { return Ok(None) };
        if i + 1 >= self.0.len() {
            return Err(format!("{name} needs a value"));
        }
        self.0.remove(i);
        Ok(Some(self.0.remove(i)))
    }

    fn needed(&mut self, name: &str) -> Result<String, String> {
        self.value(name)?.ok_or_else(|| format!("{name} is needed"))
    }

    fn process(&mut self, name: &str) -> Result<Process, String> {
        match self.value(name)? {
            None => Ok(Process::default()),
            Some(v) => Process::named(&v).ok_or_else(|| format!("{name} is invert or thru, not {v}")),
        }
    }

    /// A session's name, one that can be announced.
    fn name(&mut self) -> Result<Option<String>, String> {
        let Some(name) = self.value("--name")? else { return Ok(None) };
        let nowhere = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 1);
        pairing::session(&name, *nowhere.ip(), nowhere, 0).announcement()?;
        Ok(Some(name))
    }

    fn announce(&mut self) -> Result<Option<SocketAddrV4>, String> {
        self.value("--announce")?.map(|v| somewhere(&v)).transpose()
    }

    fn done(self) -> Result<(), String> {
        match self.0.first() {
            None => Ok(()),
            Some(a) => Err(format!("{a}: not an option here (a67-return --help)")),
        }
    }
}

/// An address and port to send to or listen at: one machine's, never a group or everyone.
pub fn address(text: &str) -> Result<SocketAddrV4, String> {
    let a: SocketAddrV4 = text.parse().map_err(|_| format!("{text}: not an IPv4 ADDR:PORT"))?;
    if a.ip().is_multicast() || a.ip().is_broadcast() {
        return Err(format!("{text}: one machine's address, not a group or a broadcast"));
    }
    Ok(a)
}

/// An address and port that something can be sent to.
fn somewhere(text: &str) -> Result<SocketAddrV4, String> {
    let a = address(text)?;
    if a.ip().is_unspecified() || a.port() == 0 {
        return Err(format!("{a}: nowhere to send to"));
    }
    Ok(a)
}

/// An address to open the control port at: one of this machine's, said, so that it is open there
/// and nowhere else.
fn bound(text: &str) -> Result<SocketAddrV4, String> {
    let a = address(text)?;
    if a.ip().is_unspecified() {
        return Err(format!("{text}: the control port is bound to one address, not to all"));
    }
    Ok(a)
}

/// A time as given: a number and `ms`, `s`, `m` or `h`.
pub fn time(text: &str) -> Result<Duration, String> {
    let bad = || format!("{text}: not a time such as 100ms, 30s, 1m or 1h");
    let split = text.find(|c: char| c.is_ascii_alphabetic()).ok_or_else(bad)?;
    let (number, unit) = text.split_at(split);
    let each = match unit {
        "ms" => 0.001,
        "s" => 1.0,
        "m" => 60.0,
        "h" => 3600.0,
        _ => return Err(bad()),
    };
    let n: f64 = number.parse().map_err(|_| bad())?;
    Duration::try_from_secs_f64(n * each).map_err(|_| bad())
}

pub fn command(mut args: impl Iterator<Item = String>) -> Result<Command, String> {
    let Some(name) = args.next() else { return Ok(Command::Help) };
    let mut o = Options(args.collect());
    if matches!(name.as_str(), "--help" | "-h" | "help") || o.flag("--help") {
        return Ok(Command::Help);
    }
    let command = match name.as_str() {
        "box" => {
            let listen = address(&o.needed("--listen")?)?;
            let process = o.process("--process")?;
            let announce = match (o.name()?, o.announce()?) {
                (Some(name), Some(to)) => Some(Announcing { name, to }),
                (None, None) => None,
                _ => return Err("the box announces with both --name and --announce".into()),
            };
            let control = o.value("--control")?.map(|v| bound(&v)).transpose()?;
            Command::Box { listen, process, announce, control }
        }
        "patch" => {
            let control = somewhere(&o.needed("--control")?)?;
            let take = match (o.value("--take")?, o.value("--since")?) {
                (Some(name), Some(v)) => Some((name, v.parse().map_err(|_| format!("{v}: not a version"))?)),
                (None, None) => None,
                _ => return Err("a change is --take NAME --since VERSION, the version it began from".into()),
            };
            Command::Patch { control, take }
        }
        "list" => {
            let listen = address(&o.needed("--listen")?)?;
            let long = o.value("--for")?.map_or(Ok(Duration::from_secs(3)), |v| time(&v))?;
            Command::List { listen, long }
        }
        "send" => {
            let mut plan = Plan::new(somewhere(&o.needed("--to")?)?);
            plan.patched = o.flag("--patched");
            plan.name = o.name()?;
            plan.announce = o.announce()?;
            if plan.announce.is_some() && plan.name.is_none() {
                return Err("--announce needs --name, what the source is called".into());
            }
            if let Some(v) = o.value("--lead")? {
                plan.lead = time(&v)?;
            }
            if let Some(v) = o.value("--for")? {
                plan.long = Some(time(&v)?);
            }
            plan.expect = o.process("--expect")?;
            let noise = o.flag("--noise");
            let seed = o.value("--seed")?;
            let source = match (noise, o.value("--file")?) {
                (true, None) => {
                    let seed = seed.map_or(Ok(1), |s| s.parse().map_err(|_| format!("{s}: not a seed")))?;
                    Given::Noise { seed }
                }
                (false, Some(path)) if seed.is_none() => Given::File(path.into()),
                _ => return Err("one source: --noise (with --seed, if wanted) or --file PATH".into()),
            };
            let reports = o.value("--reports")?.map_or_else(|| ".".into(), PathBuf::from);
            let monitor = match o.value("--monitor")? {
                None => None,
                Some(v) => Some(Monitor::named(&v).ok_or(format!("--monitor is split or null, not {v}"))?),
            };
            if monitor.is_some() {
                plan.pace = Pace::Output;
            }
            Command::Send { plan, source, reports, monitor }
        }
        _ => return Err(format!("{name}: not a command (a67-return --help)")),
    };
    o.done()?;
    Ok(command)
}

impl Command {
    pub fn run(self) -> Result<(), String> {
        match self {
            Command::Help => println!("{HELP}"),
            Command::Box { listen, process, announce, control } => {
                let socket = UdpSocket::bind(listen).map_err(|e| format!("{listen}: {e}"))?;
                let at = socket.local_addr().map_err(|e| e.to_string())?;
                // Both ports are open before the box says it is listening.
                let control = control
                    .map(|at| {
                        let port = TcpListener::bind(at).map_err(|e| format!("{at}: {e}"))?;
                        let at = port.local_addr().map_err(|e| e.to_string())?;
                        Ok::<_, String>((port, at))
                    })
                    .transpose()?;
                let stop = sys::on_interrupt();
                eprintln!("box: listening on {at}, process {}", process.name());
                if let Some(a) = &announce {
                    eprintln!("box: announcing returns to {} as \"{}\"", a.to, a.name);
                }
                if let Some((_, at)) = &control {
                    eprintln!("box: patched at {at}; taking nothing until told");
                }
                let control = control.map(|(port, _)| port);
                let (announce, control) = (announce.as_ref(), control.as_ref());
                echo::serve(&socket, process, announce, control, stop, &mut |line| eprintln!("box: {line}"))?;
            }
            Command::Send { plan, source, reports, monitor } => run_send(&plan, source, &reports, monitor)?,
            Command::Patch { control, take } => {
                let take = take.as_ref().map(|(name, since)| (name.as_str(), *since));
                print!("{}", patch::ask(control, &sys::who(), take)?);
            }
            Command::List { listen, long } => {
                let socket = UdpSocket::bind(listen).map_err(|e| format!("{listen}: {e}"))?;
                let heard = pairing::listen(&socket, long, sys::on_interrupt())?;
                if heard.is_empty() {
                    println!("nothing announced to {listen} in {} s", long.as_secs_f64());
                }
                print!("{}", heard.list());
            }
        }
        Ok(())
    }
}

fn run_send(plan: &Plan, source: Given, reports: &Path, monitor: Option<Monitor>) -> Result<(), String> {
    let (source, played) = match source {
        // What may be heard is quiet.
        Given::Noise { seed } if monitor.is_some() => {
            (Source::noise(seed, QUIET), format!("noise, seed {seed}, -30 dBFS"))
        }
        Given::Noise { seed } => (Source::noise(seed, 0), format!("noise, seed {seed}, full scale")),
        Given::File(path) => (Source::file(&path)?, format!("the file {}", path.display())),
    };
    let mut out = match monitor {
        Some(monitor) => Some((monitor, sys::output()?)),
        None => None,
    };
    // Taken now, so that a run isn't made and then found to have nowhere to be kept.
    let (path, mut file) = report::new_file(reports)?;
    let about = report::About { plan, source: played, monitor, began: sys::date() };
    eprintln!("sending to {}; interrupt to end early. The report will be {}", plan.to, path.display());
    if let Some((_, (_, Some(size)))) = &out {
        eprintln!("the pipe holds {size} bytes");
    }
    let outcome = send(plan, source, sys::on_interrupt(), &mut |given| match &mut out {
        Some((monitor, (out, _))) => monitor.write(out, given),
        None => Ok(()),
    })?;
    let text = report::render(&about, &outcome);
    // Standard output is the audio's, when there is any.
    if monitor.is_some() {
        eprint!("{text}");
    } else {
        print!("{text}");
    }
    file.write_all(text.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
    match outcome.ended {
        Ended::Restarted(why) => Err(why),
        Ended::Unpaced => {
            Err("the output takes audio faster than it plays: pipe it into a player, which sets the pace"
                .into())
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(line: &str) -> Result<Command, String> {
        command(line.split_whitespace().map(String::from))
    }

    #[test]
    fn times_are_read() {
        assert_eq!(time("100ms"), Ok(Duration::from_millis(100)));
        assert_eq!(time("1.5s"), Ok(Duration::from_millis(1500)));
        assert_eq!(time("1m"), Ok(Duration::from_secs(60)));
        assert_eq!(time("1h"), Ok(Duration::from_secs(3600)));
        for bad in ["100", "ms", "-1s", "1d", "1e99h"] {
            assert!(time(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_commands_of_the_proof_are_read() {
        let Ok(Command::Box { listen, process, announce: None, control: None }) =
            parse("box --listen 192.0.2.2:5104")
        else {
            panic!()
        };
        assert_eq!((listen.to_string().as_str(), process), ("192.0.2.2:5104", Process::Invert));
        let Ok(Command::Send { plan, source: Given::Noise { seed: 1 }, .. }) =
            parse("send --to 192.0.2.2:5104 --noise --for 1m --lead 100ms")
        else {
            panic!()
        };
        assert_eq!((plan.long, plan.lead), (Some(Duration::from_secs(60)), Duration::from_millis(100)));
        assert!(matches!(
            parse("send --to 192.0.2.2:5104 --file source.s24"),
            Ok(Command::Send { source: Given::File(_), .. })
        ));
    }

    #[test]
    fn the_pairing_is_asked_for() {
        let Ok(Command::Box { announce: Some(a), .. }) =
            parse("box --listen 192.0.2.2:5104 --name box --announce 192.0.2.1:5106")
        else {
            panic!()
        };
        assert_eq!((a.name.as_str(), a.to.port()), ("box", 5106));
        let Ok(Command::Send { plan, .. }) =
            parse("send --to 192.0.2.2:5104 --noise --name drums --announce 192.0.2.1:5106")
        else {
            panic!()
        };
        assert_eq!((plan.name.as_deref(), plan.announce.map(|a| a.port())), (Some("drums"), Some(5106)));
        let Ok(Command::List { long, .. }) = parse("list --listen 192.0.2.1:5106") else { panic!() };
        assert_eq!(long, Duration::from_secs(3));
    }

    #[test]
    fn patching_is_asked_for() {
        assert!(matches!(
            parse("box --listen 192.0.2.2:5104 --control 192.0.2.2:5105"),
            Ok(Command::Box { control: Some(_), .. })
        ));
        assert!(matches!(
            parse("send --to 192.0.2.2:5104 --noise --name drums --patched"),
            Ok(Command::Send { plan: Plan { patched: true, .. }, .. })
        ));
        assert!(matches!(parse("patch --control 192.0.2.2:5105"), Ok(Command::Patch { take: None, .. })));
        let Ok(Command::Patch { take: Some((name, since)), .. }) =
            parse("patch --control 192.0.2.2:5105 --take drums --since 4821")
        else {
            panic!()
        };
        assert_eq!((name.as_str(), since), ("drums", 4821));
    }

    #[test]
    fn what_is_not_wanted_is_refused() {
        for bad in [
            "box",
            "box --listen 239.1.2.3:5104",
            "box --listen 239.255.255.255:9875",
            "box --listen 255.255.255.255:5104",
            "send --to 192.0.2.2:5104",
            "send --to 192.0.2.2:5104 --noise --file x",
            "send --to 0.0.0.0:5104 --noise",
            "send --to 192.0.2.2:5104 --noise --loudly",
            "box --listen 192.0.2.2:5104 --process reverb",
            "play",
            "box --listen 192.0.2.2:5104 --name box",
            "box --listen 192.0.2.2:5104 --name box --announce 239.255.255.255:9875",
            "send --to 192.0.2.2:5104 --noise --announce 192.0.2.1:5106",
            "send --to 192.0.2.2:5104 --noise --name drums --announce 239.255.255.255:9875",
            "list",
            "list --listen 239.255.255.255:9875",
            "box --listen 192.0.2.2:5104 --control 0.0.0.0:5105",
            "box --listen 192.0.2.2:5104 --control 239.1.2.3:5105",
            "patch",
            "patch --control 192.0.2.2:5105 --take drums",
            "patch --control 192.0.2.2:5105 --since 4",
            "patch --control 192.0.2.2:5105 --take drums --since new",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }
}
