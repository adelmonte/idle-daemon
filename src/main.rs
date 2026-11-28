use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

pub static DEBUG: AtomicBool = AtomicBool::new(false);

macro_rules! error {
    ($($t:tt)*) => { eprintln!("idle-daemon: {}", format_args!($($t)*)) };
}

macro_rules! debug {
    ($($t:tt)*) => {
        if $crate::DEBUG.load(std::sync::atomic::Ordering::Relaxed) {
            eprintln!("idle-daemon: {}", format_args!($($t)*));
        }
    };
}

mod config;
mod exec;
mod idle;
mod logind;

use calloop::{EventLoop, channel, signals::{Signal, Signals}};
use calloop_wayland_source::WaylandSource;
use wayland_client::{Connection, globals::registry_queue_init};

use idle::Idle;
use logind::Logind;

const USAGE: &str = "usage: idle-daemon [--config FILE] [--debug]
       idle-daemon check-config [--config FILE]

Signals: SIGUSR1 goes idle now, SIGTERM/SIGINT run pending resume commands and exit.";

fn main() {
    let mut config_path = None;
    let mut check = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "-c" | "--config" => match args.next() {
                Some(p) => config_path = Some(PathBuf::from(p)),
                None => fail("--config needs a file"),
            },
            "-d" | "--debug" => DEBUG.store(true, Ordering::Relaxed),
            "check-config" => check = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                return;
            }
            "-V" | "--version" => {
                println!("idle-daemon {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            _ => fail(&format!("unknown argument {a:?}\n{USAGE}")),
        }
    }

    let cfg = config::load(config_path.as_deref()).unwrap_or_else(|e| fail(&e));
    if check {
        println!("config ok");
        return;
    }
    if let Err(e) = run(cfg) {
        fail(&e);
    }
}

fn fail(msg: &str) -> ! {
    error!("{msg}");
    std::process::exit(1);
}

fn run(mut cfg: config::Config) -> Result<(), String> {
    // Signals must be blocked before any thread starts so they all reach the signalfd.
    let mut event_loop: EventLoop<Idle> = EventLoop::try_new().map_err(|e| e.to_string())?;
    let signals = Signals::new(&[Signal::SIGTERM, Signal::SIGINT, Signal::SIGUSR1]).map_err(|e| e.to_string())?;

    let conn = Connection::connect_to_env().map_err(|e| format!("connecting to the compositor: {e}"))?;
    let (globals, queue) = registry_queue_init::<Idle>(&conn).map_err(|e| e.to_string())?;
    let mut idle = Idle::new(conn.clone(), &globals, queue.handle(), std::mem::take(&mut cfg.timeout))?;

    let logind = match Logind::connect() {
        Ok(l) => Some(l),
        Err(e) => {
            error!("logind unavailable, sleep/lock hooks and idle inhibitors are off: {e}");
            None
        }
    };

    let handle = event_loop.handle();
    if let Some(l) = &logind {
        if cfg.wants_sleep() {
            l.watch_sleep(&cfg).map_err(|e| format!("watching for sleep: {e}"))?;
        }
        if cfg.wants_session() {
            l.watch_session(&cfg).map_err(|e| format!("watching the session: {e}"))?;
        }
        let (tx, rx) = channel::channel::<bool>();
        match l.watch_idle_inhibitors(tx) {
            Ok(()) => {
                handle
                    .insert_source(rx, |event, _, idle: &mut Idle| {
                        if let channel::Event::Msg(blocked) = event {
                            debug!("logind idle inhibitor {}", if blocked { "taken" } else { "released" });
                            if blocked { idle.disable() } else { idle.enable() }
                        }
                    })
                    .map_err(|e| e.to_string())?;
            }
            Err(e) => error!("watching idle inhibitors: {e}"),
        }
    }

    let stop = event_loop.get_signal();
    handle
        .insert_source(signals, move |event, _, idle| match event.signal() {
            Signal::SIGUSR1 => idle.idle_now(),
            _ => stop.stop(),
        })
        .map_err(|e| e.to_string())?;
    WaylandSource::new(conn, queue).insert(handle).map_err(|e| e.to_string())?;

    if logind.as_ref().is_some_and(Logind::idle_blocked) {
        debug!("a logind idle inhibitor is held, timeouts start disabled");
    } else {
        idle.enable();
    }

    let result = event_loop.run(None, &mut idle, |_| {}).map_err(|e| format!("lost the compositor: {e}"));
    idle.shutdown();
    result
}

