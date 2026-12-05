//! What the standard library doesn't offer: Linux's.

use std::net::UdpSocket;
use std::os::fd::AsRawFd;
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
