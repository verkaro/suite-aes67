//! What the standard library doesn't offer: Linux's.

use std::fs::File;
use std::net::UdpSocket;
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::fs::FileTypeExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use crate::source::splitmix;

/// A number for a timestamp's base, an SSRC or a first sequence number: different each time, and
/// no secret.
pub fn chance() -> u32 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
    let mut state = now ^ ((std::process::id() as u64) << 32);
    (splitmix(&mut state) >> 32) as u32
}

/// Who is at this command, for a change to be credited to: the login and this machine's name.
/// A claim, not proof.
pub fn who() -> String {
    let user = std::env::var("USER").unwrap_or_else(|_| "someone".into());
    let mut name = [0u8; 256];
    // SAFETY: `gethostname` writes at most the length given into the buffer.
    let ok = unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len() - 1) } == 0;
    let end = name.iter().position(|&b| b == 0).unwrap_or(0);
    match (ok, end) {
        (true, 1..) => format!("{user}@{}", String::from_utf8_lossy(&name[..end])),
        _ => format!("{user}@somewhere"),
    }
}

/// The date and time here, now, as a report gives it.
pub fn date() -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as libc::time_t);
    let mut text = [0u8; 64];
    // SAFETY: `localtime_r` fills a zeroed struct of its own type; `strftime` writes at most the
    // buffer's length and says how much.
    let n = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&now, &mut tm).is_null() {
            return "at an unknown time".into();
        }
        libc::strftime(text.as_mut_ptr().cast(), text.len(), c"%Y-%m-%d %H:%M:%S %z".as_ptr(), &tm)
    };
    String::from_utf8_lossy(&text[..n]).into_owned()
}

/// Sleeps until a time on the monotonic clock. Waking late doesn't move what follows.
pub fn sleep_until(at: Instant) {
    let wait = at.saturating_duration_since(Instant::now());
    if !wait.is_zero() {
        thread::sleep(wait);
    }
}

/// Asks for room for a few seconds of packets if the reader falls behind. The kernel caps it at
/// `net.core.rmem_max`.
pub fn room(socket: &UdpSocket) {
    let room: libc::c_int = 4 << 20;
    // SAFETY: an integer option set on a socket that is borrowed, from a value of its size.
    unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_RCVBUF,
            &room as *const _ as *const libc::c_void,
            std::mem::size_of_val(&room) as libc::socklen_t,
        );
    }
}

/// Standard output as a file with no buffer of its own, if it is a pipe or a socket: something
/// that takes audio at its own pace. A pipe is made as small as one goes, so that little waits
/// in it, and its size returned.
pub fn output() -> Result<(File, Option<usize>), String> {
    let said = |e: std::io::Error| format!("standard output: {e}");
    let out = File::from(std::io::stdout().as_fd().try_clone_to_owned().map_err(said)?);
    let kind = out.metadata().map_err(said)?.file_type();
    if kind.is_socket() {
        return Ok((out, None));
    }
    if !kind.is_fifo() {
        return Err("monitoring writes audio at the pace it is taken: pipe it into a player".into());
    }
    // SAFETY: an integer set on a descriptor that is open here.
    let size = unsafe { libc::fcntl(out.as_raw_fd(), libc::F_SETPIPE_SZ, 4096 as libc::c_int) };
    Ok((out, (size > 0).then_some(size as usize)))
}

static INTERRUPTED: AtomicBool = AtomicBool::new(false);

extern "C" fn interrupted(_: libc::c_int) {
    INTERRUPTED.store(true, Ordering::SeqCst);
}

/// From now on the first SIGINT or SIGTERM sets the flag returned, so a run can end and say what
/// it saw. A second one ends the program.
pub fn on_interrupt() -> &'static AtomicBool {
    // SAFETY: the handler stores to an atomic and nothing else; the struct is zeroed and then
    // filled in.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = interrupted as *const () as usize;
        action.sa_flags = libc::SA_RESETHAND;
        libc::sigemptyset(&mut action.sa_mask);
        libc::sigaction(libc::SIGINT, &action, std::ptr::null_mut());
        libc::sigaction(libc::SIGTERM, &action, std::ptr::null_mut());
    }
    &INTERRUPTED
}
