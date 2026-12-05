//! A box of a test's own, on `127.0.0.1`, a run against it, and a relay between.

#![allow(dead_code)] // each file of tests uses its part

pub mod relay;

use std::net::{SocketAddr, SocketAddrV4, TcpListener, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};

use a67_return::audio::Process;
use a67_return::echo::{self, Announcing};
use a67_return::run::Given;
use a67_return::send::{Outcome, Plan, send};
use a67_return::source::Source;

pub fn local() -> UdpSocket {
    UdpSocket::bind("127.0.0.1:0").unwrap()
}

pub fn v4(socket: &UdpSocket) -> SocketAddrV4 {
    match socket.local_addr().unwrap() {
        SocketAddr::V4(a) => a,
        SocketAddr::V6(a) => panic!("{a}"),
    }
}

pub struct Box_ {
    pub at: SocketAddrV4,
    /// Its control port, if it is patched.
    pub control: Option<SocketAddrV4>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Box_ {
    pub fn start(process: Process) -> Box_ {
        Box_::on(local(), process)
    }

    pub fn on(socket: UdpSocket, process: Process) -> Box_ {
        Box_::announcing(socket, process, None)
    }

    pub fn announcing(socket: UdpSocket, process: Process, announce: Option<Announcing>) -> Box_ {
        Box_::serving(socket, process, announce, None)
    }

    /// An inverting box with a control port.
    pub fn patched(announce: Option<Announcing>) -> Box_ {
        let port = TcpListener::bind("127.0.0.1:0").unwrap();
        Box_::serving(local(), Process::Invert, announce, Some(port))
    }

    fn serving(
        socket: UdpSocket,
        process: Process,
        announce: Option<Announcing>,
        port: Option<TcpListener>,
    ) -> Box_ {
        let at = v4(&socket);
        let control = port.as_ref().map(|p| match p.local_addr().unwrap() {
            SocketAddr::V4(a) => a,
            SocketAddr::V6(a) => panic!("{a}"),
        });
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let thread = thread::spawn(move || {
            echo::serve(&socket, process, announce.as_ref(), port.as_ref(), &stopped, &mut |_| {}).unwrap()
        });
        Box_ { at, control, stop, thread: Some(thread) }
    }

    /// Stops it, and waits until its socket is let go.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            t.join().unwrap();
        }
    }
}

impl Drop for Box_ {
    fn drop(&mut self) {
        self.stop();
    }
}

/// A run to its end, and every packet's time as it was heard.
pub fn run(plan: &Plan, source: Source) -> (Outcome, Vec<Given>) {
    let mut heard = Vec::new();
    let outcome = send(plan, source, &AtomicBool::new(false), &mut |g| {
        heard.push(g.clone());
        Ok(())
    })
    .unwrap();
    (outcome, heard)
}

/// A new, empty folder of a test's own.
pub fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("a67-return-{name}-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    dir
}
