//! Single-instance lock over a Unix domain socket in the data dir.
//!
//! The first instance binds `<dir>/radar.sock` and forwards one message per
//! secondary launch to [`PrimaryInstance::try_recv_ping`] (Task 15 toggles
//! the popup on each ping). A later instance pings the listener and reports
//! [`Instance::Secondary`] so the caller can exit.
//!
//! Probe/cleanup/bind are made mutually exclusive by a `flock` on
//! `<dir>/gitlabradar.lock`, held for the primary's process lifetime: two
//! near-simultaneous launches can never both pass the connect probe and
//! unlink each other's socket. The kernel releases the flock if the holder
//! dies, which also covers the crashed-instance case.

use std::fs::{self, File, TryLockError};
use std::io::{self, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::Duration;

/// Socket file name inside the data dir.
pub const SOCKET_NAME: &str = "radar.sock";
/// flock file name inside the data dir; held for the primary's lifetime.
pub const LOCK_NAME: &str = "gitlabradar.lock";

/// Ping attempts while the lock is held but the socket is not up yet (the
/// holder may still be between taking the lock and binding).
const PING_RETRIES: u32 = 50;
const PING_RETRY_INTERVAL: Duration = Duration::from_millis(20);

/// Outcome of claiming the single-instance lock.
pub enum Instance {
    /// This process owns the app; `pings` carries secondary launches.
    Primary(PrimaryInstance),
    /// Another instance is running and has been pinged; the caller exits.
    Secondary,
}

/// Guard for the primary instance: owns the lock file (flock held for the
/// process lifetime) and a background thread that accepts connections and
/// forwards one message per ping.
pub struct PrimaryInstance {
    socket_path: PathBuf,
    _lock: File,
    pings: Receiver<()>,
}

impl PrimaryInstance {
    /// Next ping from a secondary launch, if one arrived since the last call.
    pub fn try_recv_ping(&self) -> Result<(), TryRecvError> {
        self.pings.try_recv()
    }
}

impl Drop for PrimaryInstance {
    fn drop(&mut self) {
        // Remove the socket while the flock is still held (Drop runs before
        // field teardown releases `_lock`) so the next launch never sees a
        // stale lock, then a stale socket.
        let _ = fs::remove_file(&self.socket_path);
    }
}

/// Claims the single-instance lock for `data_dir` (which must exist).
pub fn acquire(data_dir: &Path) -> io::Result<Instance> {
    let socket_path = data_dir.join(SOCKET_NAME);
    let lock = File::create(data_dir.join(LOCK_NAME))?;

    for _ in 0..PING_RETRIES {
        match lock.try_lock() {
            // Sole candidate: any socket file is stale, clean up and bind.
            Ok(()) => return bind_primary(&socket_path, lock),
            Err(TryLockError::Error(err)) => return Err(err),
            Err(TryLockError::WouldBlock) => {
                // A primary holds the lock: it is live, or still starting up
                // (socket not bound yet). Ping once the socket answers; if
                // the holder died meanwhile, the next round takes the lock.
                if ping(&socket_path).is_ok() {
                    return Ok(Instance::Secondary);
                }
                thread::sleep(PING_RETRY_INTERVAL);
            }
        }
    }
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        "another instance holds the lock but does not answer pings",
    ))
}

/// Sole lock holder: clear any stale socket and bind the ping listener.
fn bind_primary(socket_path: &Path, lock: File) -> io::Result<Instance> {
    let _ = fs::remove_file(socket_path);
    let listener = match UnixListener::bind(socket_path) {
        Ok(listener) => listener,
        Err(err) => return on_bind_error(err, socket_path),
    };
    let (ping_tx, ping_rx) = mpsc::channel();
    thread::Builder::new()
        .name("gitlabradar-single-instance".into())
        .spawn(move || accept_pings(listener, &ping_tx))?;
    Ok(Instance::Primary(PrimaryInstance {
        socket_path: socket_path.to_owned(),
        _lock: lock,
        pings: ping_rx,
    }))
}

/// Maps a failed bind: `AddrInUse` means a live winner owns the socket (a
/// race that flock could not exclude, e.g. on filesystems without working
/// locks) — ping it and stand down; anything else is fatal.
fn on_bind_error(err: io::Error, socket_path: &Path) -> io::Result<Instance> {
    if err.kind() == io::ErrorKind::AddrInUse {
        let _ = ping(socket_path);
        Ok(Instance::Secondary)
    } else {
        Err(err)
    }
}

fn accept_pings(listener: UnixListener, pings: &mpsc::Sender<()>) {
    for stream in listener.incoming() {
        match stream {
            Ok(mut stream) => {
                // Consume the ping byte so the peer's write completes.
                let mut byte = [0u8; 1];
                let _ = stream.read(&mut byte);
                if pings.send(()).is_err() {
                    break; // primary guard dropped: shutting down
                }
            }
            Err(err) => eprintln!("gitlabradar: ping accept failed: {err}"),
        }
    }
}

/// Sends one ping byte to the listener at `socket_path`.
fn ping(socket_path: &Path) -> io::Result<()> {
    let mut stream = UnixStream::connect(socket_path)?;
    stream.write_all(b"p")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bind_addr_in_use_stands_down_and_pings_the_winner() {
        let dir = std::env::temp_dir().join(format!(
            "gitlabradar-single-instance-unit-{}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        let socket_path = dir.join(SOCKET_NAME);
        let winner = UnixListener::bind(&socket_path).unwrap();

        let err = io::Error::from(io::ErrorKind::AddrInUse);
        match on_bind_error(err, &socket_path).unwrap() {
            Instance::Secondary => {}
            Instance::Primary(_) => panic!("bind under a live listener must stand down"),
        }
        // Any other bind error stays fatal.
        assert!(on_bind_error(io::Error::other("disk"), &socket_path).is_err());

        // The winner received our ping byte.
        let (mut stream, _) = winner.accept().unwrap();
        let mut byte = [0u8; 1];
        stream.read_exact(&mut byte).unwrap();
        assert_eq!(byte[0], b'p');
    }
}
