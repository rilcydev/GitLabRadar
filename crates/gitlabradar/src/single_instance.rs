//! Single-instance lock over a Unix domain socket in the data dir.
//!
//! The first instance binds `<dir>/radar.sock` and forwards one message per
//! secondary launch to [`PrimaryInstance::try_recv_ping`] (Task 15 toggles
//! the popup on each ping). A later instance finds a live listener, pings it
//! and reports [`Instance::Secondary`] so the caller can exit.

use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

/// Socket file name inside the data dir.
pub const SOCKET_NAME: &str = "radar.sock";

/// Outcome of claiming the single-instance lock.
pub enum Instance {
    /// This process owns the app; `pings` carries secondary launches.
    Primary(PrimaryInstance),
    /// Another instance is running and has been pinged; the caller exits.
    Secondary,
}

/// Guard for the primary instance: owns the listener; a background thread
/// accepts connections and forwards one message per ping.
pub struct PrimaryInstance {
    socket_path: PathBuf,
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
        // Remove the socket file so the next launch doesn't see a stale lock.
        let _ = fs::remove_file(&self.socket_path);
    }
}

/// Claims the single-instance lock for `data_dir` (which must exist).
///
/// A crashed instance leaves the socket file behind; connecting to it fails,
/// so this clears the stale file and binds a fresh listener.
pub fn acquire(data_dir: &Path) -> io::Result<Instance> {
    let socket_path = data_dir.join(SOCKET_NAME);

    // A live instance accepts the connection; ping it and stand down.
    if let Ok(mut stream) = UnixStream::connect(&socket_path) {
        let _ = stream.write_all(b"p");
        return Ok(Instance::Secondary);
    }
    let _ = fs::remove_file(&socket_path);

    let listener = UnixListener::bind(&socket_path)?;
    let (ping_tx, ping_rx) = mpsc::channel();
    thread::Builder::new()
        .name("gitlabradar-single-instance".into())
        .spawn(move || {
            for stream in listener.incoming() {
                match stream {
                    Ok(mut stream) => {
                        // Consume the ping byte so the peer's write completes.
                        let mut byte = [0u8; 1];
                        let _ = stream.read(&mut byte);
                        if ping_tx.send(()).is_err() {
                            break; // primary guard dropped: shutting down
                        }
                    }
                    Err(err) => eprintln!("gitlabradar: ping accept failed: {err}"),
                }
            }
        })?;
    Ok(Instance::Primary(PrimaryInstance {
        socket_path,
        pings: ping_rx,
    }))
}
