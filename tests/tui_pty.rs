//! End-to-end TUI tests against the real `gameup` binary on a pseudo-terminal
//! (SPEC C6: the TUI exercised against a local archive and a loopback
//! torrent). These tests spawn the binary on a pty, drive it with real key
//! bytes, and assert on what the terminal actually renders — no headless
//! shortcuts.
//!
//! Unix-only (openpty/fork); the whole file is gated accordingly.

#![cfg(unix)]

use std::io::{ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::io::FromRawFd;
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::time::{Duration, Instant};

const GAMEUP: &str = env!("CARGO_BIN_EXE_gameup");
/// Generous per-step timeout: the plan/run workers do real I/O.
const STEP_TIMEOUT: Duration = Duration::from_secs(30);

/// A spawned TUI on its own pty: the master side for I/O, the child pid.
struct Pty {
    master: std::fs::File,
    pid: i32,
}

impl Pty {
    /// Spawn `gameup` on a fresh 80x24 pty.
    fn spawn() -> Self {
        let mut master: libc::c_int = 0;
        let mut slave: libc::c_int = 0;
        let size = libc::winsize {
            ws_row: 24,
            ws_col: 80,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        // SAFETY: openpty with null termios/winsize args uses the defaults
        // passed in; the pointers we pass are all valid or null.
        let rc = unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &size,
            )
        };
        assert_eq!(rc, 0, "openpty failed");

        // Build the command before forking; only async-signal-safe calls and
        // exec are allowed in the child afterwards.
        let mut cmd = Command::new(GAMEUP);
        cmd.env("TERM", "xterm-256color");

        let pid = unsafe { libc::fork() };
        assert!(pid >= 0, "fork failed");
        if pid == 0 {
            // Child: new session, become the pty's controlling terminal, and
            // wire stdin/stdout/stderr to the slave side.
            unsafe {
                libc::setsid();
                libc::ioctl(slave, libc::TIOCSCTTY, 0 as libc::c_ulong);
                libc::dup2(slave, 0);
                libc::dup2(slave, 1);
                libc::dup2(slave, 2);
                if slave > 2 {
                    libc::close(slave);
                }
                if master > 2 {
                    libc::close(master);
                }
            }
            let _ = cmd.exec();
            std::process::exit(127);
        }

        // Parent: keep only the master side.
        // SAFETY: `slave` is closed here and never used again; `master` is
        // transferred to a File that owns it from now on.
        unsafe {
            libc::close(slave);
        }
        let master = unsafe { std::fs::File::from_raw_fd(master) };
        Self { master, pid }
    }

    fn write_keys(&mut self, keys: &str) {
        self.master
            .write_all(keys.as_bytes())
            .expect("writing to the pty master failed");
    }

    /// Read output until `marker` shows up in freshly received bytes (or the
    /// deadline passes). Only new output is searched, so waiting for a menu
    /// hint after leaving a form really waits for the menu to be redrawn;
    /// a short tail carries over so a marker split across reads still
    /// matches. Returns whether the marker was seen.
    fn wait_for(&mut self, marker: &str) -> bool {
        let deadline = Instant::now() + STEP_TIMEOUT;
        let mut tail = String::new();
        let mut buf = [0u8; 8192];
        while Instant::now() < deadline {
            // SAFETY: a single valid pollfd for the master fd.
            let mut pfd = libc::pollfd {
                fd: self.master.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let rc = unsafe { libc::poll(&mut pfd, 1, 100) };
            if rc < 0 {
                return false;
            }
            if rc == 0 {
                continue;
            }
            let n = match self.master.read(&mut buf) {
                Ok(0) => return false, // EOF: the child exited.
                Ok(n) => n,
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                Err(_) => return false,
            };
            let window = format!("{tail}{}", String::from_utf8_lossy(&buf[..n]));
            if window.contains(marker) {
                return true;
            }
            // Keep the last few characters so a marker split across reads
            // still matches (on char boundaries).
            let chars = window.chars().count();
            tail = if chars > 16 {
                window.chars().skip(chars - 16).collect()
            } else {
                window
            };
        }
        false
    }

    /// Drain output until the child exits (or the deadline passes, after
    /// which it is killed). Returns the raw wait status on clean exit.
    fn wait_exit(&mut self) -> Option<i32> {
        let deadline = Instant::now() + STEP_TIMEOUT;
        let mut buf = [0u8; 8192];
        loop {
            // Drain so a chatty child never blocks on a full pty buffer.
            // SAFETY: a single valid pollfd with a zero timeout.
            let mut pfd = libc::pollfd {
                fd: self.master.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            if unsafe { libc::poll(&mut pfd, 1, 0) } > 0 {
                let _ = self.master.read(&mut buf);
            }
            let mut status: libc::c_int = 0;
            // SAFETY: a valid child pid and status pointer.
            let rc = unsafe { libc::waitpid(self.pid, &mut status, libc::WNOHANG) };
            if rc == self.pid {
                return Some(status);
            }
            if Instant::now() >= deadline {
                // SAFETY: our own child; kill + reap so nothing is left.
                unsafe {
                    libc::kill(self.pid, libc::SIGKILL);
                    libc::waitpid(self.pid, &mut status, 0);
                }
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        // Never leave a stray TUI behind, even if a test panicked earlier.
        unsafe {
            libc::kill(self.pid, libc::SIGKILL);
            let mut status: libc::c_int = 0;
            libc::waitpid(self.pid, &mut status, 0);
        }
    }
}

/// Arrow-down escape sequence as crossterm parses it in raw mode.
const DOWN: &str = "\x1b[B";
const ENTER: &str = "\r";

#[test]
fn menu_navigates_and_quits_on_a_real_terminal() {
    let mut pty = Pty::spawn();

    // The main menu renders (title). NB: ratatui's diff skips unchanged
    // cells with cursor moves, so stream markers must be single words that
    // arrive in one contiguous run — never text with spaces.
    assert!(pty.wait_for("GameUP"), "menu title");

    // Down moves to Install; Enter opens its source form.
    pty.write_keys(DOWN);
    pty.write_keys(ENTER);
    assert!(pty.wait_for("Source:"), "install source form");

    // Esc goes back. Wait for the menu to be redrawn before the next key:
    // a lone Esc byte and a following 'q' in one input chunk would parse
    // as Alt+q instead.
    pty.write_keys("\x1b");
    assert!(pty.wait_for("Quit"), "back at the menu");

    // q quits cleanly.
    pty.write_keys("q");
    assert_clean_exit(&mut pty);
}

/// Build a small two-file ZIP with the `zip` crate (a dev-dependency), so
/// the fixtures never depend on an external tool.
fn make_archive(dir: &std::path::Path) -> std::path::PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let archive = dir.join("game.zip");
    let file = std::fs::File::create(&archive).unwrap();
    let mut zw = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    zw.start_file("a.txt", opts).unwrap();
    zw.write_all(b"alpha").unwrap();
    zw.start_file("b.txt", opts).unwrap();
    zw.write_all(b"beta").unwrap();
    zw.finish().unwrap();
    archive
}

/// Assert a clean exit status 0 for a child that exited after `q`.
fn assert_clean_exit(pty: &mut Pty) {
    let status = pty.wait_exit();
    assert!(status.is_some(), "the TUI did not exit after q");
    let status = status.unwrap();
    assert!(
        libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0,
        "unexpected exit status {status}"
    );
}

#[test]
fn update_flow_plans_and_runs_a_real_archive() {
    let root = std::env::temp_dir().join(format!("gameup-pty-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let archive = make_archive(&root);
    let target = root.join("install");

    let mut pty = Pty::spawn();

    // Menu -> Enter opens Update (already selected) on the source form.
    // Markers are single contiguous words: see the note in the menu test.
    assert!(pty.wait_for("GameUP"), "menu");
    pty.write_keys(ENTER);
    assert!(pty.wait_for("Source:"), "source form");

    // Type the archive path and continue.
    pty.write_keys(archive.to_str().expect("utf-8 temp path"));
    pty.write_keys(ENTER);

    // Target: a fresh directory (no replacement confirmation). NB: markers
    // are plain words — a cell the diff considers unchanged (e.g. a colon
    // at the same column on both screens) would be skipped with a cursor
    // move and fragment the marker.
    assert!(pty.wait_for("Target"), "target form");
    pty.write_keys(target.to_str().expect("utf-8 temp path"));
    pty.write_keys(ENTER);

    // Prefix: skip with Enter.
    assert!(pty.wait_for("Prefix"), "prefix form");
    pty.write_keys(ENTER);

    // Options: start with the defaults.
    assert!(pty.wait_for("Force"), "options screen");
    pty.write_keys(ENTER);

    // Planning runs for real, then the plan screen lists the new files.
    assert!(pty.wait_for("NEW"), "plan screen");
    pty.write_keys(ENTER);

    // The run writes both files, then the result screen appears. NB: the
    // marker is the result screen's title word — the working log also
    // contains a "written" line before the result screen is drawn, so
    // waiting for that word would race the screen transition.
    assert!(pty.wait_for("Result"), "result screen");
    assert!(target.join("a.txt").is_file(), "a.txt was not written");
    assert!(target.join("b.txt").is_file(), "b.txt was not written");

    // Close the result, then quit from the menu.
    pty.write_keys(ENTER);
    assert!(pty.wait_for("Quit"), "back at the menu");
    pty.write_keys("q");
    assert_clean_exit(&mut pty);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn torrent_flow_downloads_from_a_loopback_seeder() {
    use gameup::torrent::{self, Seeder};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let root = std::env::temp_dir().join(format!("gameup-pty-torrent-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let archive = make_archive(&root);
    let target = root.join("install");

    // Seed the archive from a local session, like the integration tests do.
    let torrent_bytes = torrent::create_torrent_bytes(&archive, 32 * 1024).unwrap();
    let torrent_path = root.join("game.torrent");
    std::fs::write(&torrent_path, &torrent_bytes).unwrap();
    let seed_port = torrent::pick_free_port().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let seeder = {
        let archive = archive.clone();
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || {
            let mut seeder = Seeder::start(torrent_bytes, &archive, seed_port, false).unwrap();
            // Service the session until the test is done with it.
            while !stop.load(Ordering::Relaxed) {
                seeder.tick();
                std::thread::sleep(Duration::from_millis(20));
            }
        })
    };

    let mut pty = Pty::spawn();

    // Menu -> Update -> Torrent mode.
    assert!(pty.wait_for("GameUP"), "menu");
    pty.write_keys(ENTER);
    assert!(pty.wait_for("Source"), "source form");
    pty.write_keys("\t"); // Tab: switch to Torrent mode
    assert!(pty.wait_for("Torrent"), "torrent mode");
    pty.write_keys(torrent_path.to_str().expect("utf-8 temp path"));
    pty.write_keys(ENTER);

    // Target and (skipped) prefix.
    assert!(pty.wait_for("Target"), "target form");
    pty.write_keys(target.to_str().expect("utf-8 temp path"));
    pty.write_keys(ENTER);
    assert!(pty.wait_for("Prefix"), "prefix form");
    pty.write_keys(ENTER);

    // Options: move to the peers row (after the filter rows) and add the
    // seeder.
    assert!(pty.wait_for("Force"), "options screen");
    for _ in 0..9 {
        pty.write_keys(DOWN);
    }
    pty.write_keys(&format!("127.0.0.1:{seed_port}"));
    pty.write_keys(ENTER);

    // Planning opens the torrent and reads the central directory.
    assert!(pty.wait_for("NEW"), "plan screen");
    pty.write_keys(ENTER);

    // The run downloads the pieces from the loopback seeder. NB: the
    // marker is the result screen's title word — the working log also
    // contains a "written" line before the result screen is drawn, so
    // waiting for that word would race the screen transition.
    assert!(pty.wait_for("Result"), "result screen");
    assert!(target.join("a.txt").is_file(), "a.txt was not written");
    assert!(target.join("b.txt").is_file(), "b.txt was not written");

    // Close the result, then quit from the menu.
    pty.write_keys(ENTER);
    assert!(pty.wait_for("Quit"), "back at the menu");
    pty.write_keys("q");
    assert_clean_exit(&mut pty);

    stop.store(true, Ordering::Relaxed);
    seeder.join().unwrap();
    let _ = std::fs::remove_dir_all(&root);
}
