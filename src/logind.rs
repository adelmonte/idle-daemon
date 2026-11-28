use calloop::channel::Sender;
use zbus::blocking::{Connection, Proxy, fdo::PropertiesProxy, proxy::Builder};
use zbus::proxy::CacheProperties;
use zbus::zvariant::{OwnedFd, OwnedObjectPath};

use crate::config::Config;
use crate::exec;

const DEST: &str = "org.freedesktop.login1";
const PATH: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const SESSION: &str = "org.freedesktop.login1.Session";

pub struct Logind {
    manager: Proxy<'static>,
}

impl Logind {
    pub fn connect() -> zbus::Result<Self> {
        let conn = Connection::system()?;
        let manager = Builder::new(&conn)
            .destination(DEST)?
            .path(PATH)?
            .interface(MANAGER)?
            .cache_properties(CacheProperties::No)
            .build()?;
        Ok(Logind { manager })
    }

    /// Whether something holds a logind "idle" inhibitor lock.
    pub fn idle_blocked(&self) -> bool {
        match self.manager.get_property::<String>("BlockInhibited") {
            Ok(what) => what.split(':').any(|w| w == "idle"),
            Err(e) => {
                error!("reading BlockInhibited: {e}");
                false
            }
        }
    }

    /// Sends `idle_blocked()` on `tx` each time it changes.
    pub fn watch_idle_inhibitors(&self, tx: Sender<bool>) -> zbus::Result<()> {
        let props = PropertiesProxy::builder(self.manager.connection())
            .destination(DEST)?
            .path(PATH)?
            .build()?;
        let changes = props.receive_properties_changed()?;
        let this = Logind { manager: self.manager.clone() };
        let mut last = this.idle_blocked();
        std::thread::spawn(move || {
            for signal in changes {
                let Ok(args) = signal.args() else { continue };
                if args.interface_name.as_str() != MANAGER {
                    continue;
                }
                let touched = args.changed_properties.contains_key("BlockInhibited")
                    || args.invalidated_properties.iter().any(|p| *p == "BlockInhibited");
                if !touched {
                    continue;
                }
                let now = this.idle_blocked();
                if now != last {
                    last = now;
                    if tx.send(now).is_err() {
                        break;
                    }
                }
            }
        });
        Ok(())
    }

    /// Runs before-sleep while holding a delay lock, so the system waits
    /// for it (up to logind's InhibitDelayMaxSec) before suspending.
    pub fn watch_sleep(&self, cfg: &Config) -> zbus::Result<()> {
        let before = cfg.before_sleep.clone();
        let after = cfg.after_resume.clone();
        let manager = self.manager.clone();
        let signals = manager.receive_signal("PrepareForSleep")?;
        let mut lock = if before.is_some() { inhibit_sleep(&manager) } else { None };
        std::thread::spawn(move || {
            for msg in signals {
                let going_down = match msg.body().deserialize::<bool>() {
                    Ok(b) => b,
                    Err(e) => {
                        error!("PrepareForSleep: {e}");
                        continue;
                    }
                };
                debug!("PrepareForSleep({going_down})");
                if going_down {
                    if let Some(cmd) = &before {
                        exec::run(cmd);
                    }
                    drop(lock.take());
                } else {
                    if before.is_some() && lock.is_none() {
                        lock = inhibit_sleep(&manager);
                    }
                    if let Some(cmd) = &after {
                        exec::run(cmd);
                    }
                }
            }
        });
        Ok(())
    }

    /// Runs the lock/unlock commands on this session's Lock and Unlock
    /// signals (`loginctl lock-session`, `loginctl unlock-session`).
    pub fn watch_session(&self, cfg: &Config) -> zbus::Result<()> {
        let path = self.session()?;
        debug!("session {}", path.as_str());
        let session: Proxy = Builder::new(self.manager.connection())
            .destination(DEST)?
            .path(path)?
            .interface(SESSION)?
            .cache_properties(CacheProperties::No)
            .build()?;
        for (signal, cmd) in [("Lock", &cfg.lock), ("Unlock", &cfg.unlock)] {
            let Some(cmd) = cmd.clone() else { continue };
            let signals = session.receive_signal(signal)?;
            std::thread::spawn(move || {
                for _ in signals {
                    debug!("{signal} signal");
                    exec::run(&cmd);
                }
            });
        }
        Ok(())
    }

    fn session(&self) -> zbus::Result<OwnedObjectPath> {
        let by_id = |id: &str| self.manager.call::<_, _, OwnedObjectPath>("GetSession", &(id,));
        if let Ok(p) = by_id("auto") {
            return Ok(p);
        }
        if let Some(id) = std::env::var("XDG_SESSION_ID").ok().filter(|s| !s.is_empty())
            && let Ok(p) = by_id(&id)
        {
            return Ok(p);
        }
        self.manager.call("GetSessionByPID", &(std::process::id(),))
    }
}

fn inhibit_sleep(manager: &Proxy<'_>) -> Option<OwnedFd> {
    let args = ("sleep", "idle-daemon", "Running the before-sleep command", "delay");
    match manager.call::<_, _, OwnedFd>("Inhibit", &args) {
        Ok(fd) => {
            debug!("holding sleep delay lock");
            Some(fd)
        }
        Err(e) => {
            error!("taking sleep delay lock: {e}");
            None
        }
    }
}
