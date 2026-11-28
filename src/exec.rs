use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;

/// Runs `sh -c cmd` and waits for it.
pub fn run(cmd: &str) {
    debug!("run: {cmd}");
    let mut command = Command::new("sh");
    command.arg("-c").arg(cmd).stdin(Stdio::null());
    // The daemon blocks its signals for signalfd; children must not inherit that.
    unsafe {
        command.pre_exec(|| {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::pthread_sigmask(libc::SIG_SETMASK, &set, std::ptr::null_mut());
            Ok(())
        });
    }
    match command.status() {
        Ok(s) if s.success() => debug!("done: {cmd}"),
        Ok(s) => match (s.code(), s.signal()) {
            (Some(c), _) => error!("{cmd:?} exited with status {c}"),
            (_, Some(sig)) => error!("{cmd:?} killed by signal {sig}"),
            _ => error!("{cmd:?} failed"),
        },
        Err(e) => error!("{cmd:?}: {e}"),
    }
}

/// Runs commands one after another on its own thread, so an idle command
/// always finishes before its resume command starts and the event loop
/// never waits on either.
pub struct Queue {
    tx: Option<Sender<String>>,
    thread: Option<JoinHandle<()>>,
}

impl Queue {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel::<String>();
        let thread = std::thread::spawn(move || {
            for cmd in rx {
                run(&cmd);
            }
        });
        Queue { tx: Some(tx), thread: Some(thread) }
    }

    pub fn push(&self, cmd: &str) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(cmd.to_string());
        }
    }

    /// Waits for everything queued so far to finish.
    pub fn finish(&mut self) {
        self.tx = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
