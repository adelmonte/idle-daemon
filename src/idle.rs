use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle,
    globals::{GlobalListContents, GlobalList},
    protocol::{wl_registry::WlRegistry, wl_seat::WlSeat},
};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1::{self, ExtIdleNotificationV1},
    ext_idle_notifier_v1::ExtIdleNotifierV1,
};

use crate::config;
use crate::exec::Queue;

struct Timer {
    seconds: u32,
    idle: Option<String>,
    resume: Option<String>,
    queue: Queue,
    notification: Option<ExtIdleNotificationV1>,
    idled: bool,
    forced: bool,
}

pub struct Idle {
    conn: Connection,
    qh: QueueHandle<Idle>,
    notifier: ExtIdleNotifierV1,
    seat: WlSeat,
    timers: Vec<Timer>,
    enabled: bool,
}

impl Idle {
    pub fn new(
        conn: Connection,
        globals: &GlobalList,
        qh: QueueHandle<Idle>,
        timeouts: Vec<config::Timeout>,
    ) -> Result<Self, String> {
        let notifier = globals
            .bind::<ExtIdleNotifierV1, _, _>(&qh, 1..=2, ())
            .map_err(|_| "the compositor does not support ext-idle-notify-v1".to_string())?;
        let seat = globals
            .bind::<WlSeat, _, _>(&qh, 1..=1, ())
            .map_err(|_| "the compositor has no seat".to_string())?;
        let timers = timeouts
            .into_iter()
            .map(|t| Timer {
                seconds: t.seconds,
                idle: t.idle,
                resume: t.resume,
                queue: Queue::new(),
                notification: None,
                idled: false,
                forced: false,
            })
            .collect();
        Ok(Idle { conn, qh, notifier, seat, timers, enabled: false })
    }

    fn arm(&mut self, i: usize, immediate: bool) {
        let t = &mut self.timers[i];
        if let Some(n) = t.notification.take() {
            n.destroy();
        }
        t.forced = immediate;
        t.notification = Some(if immediate && self.notifier.version() >= 2 {
            self.notifier.get_input_idle_notification(0, &self.seat, &self.qh, i)
        } else {
            let ms = if immediate { 0 } else { t.seconds.saturating_mul(1000) };
            self.notifier.get_idle_notification(ms, &self.seat, &self.qh, i)
        });
    }

    fn disarm(&mut self, i: usize) {
        let t = &mut self.timers[i];
        if let Some(n) = t.notification.take() {
            n.destroy();
        }
        t.forced = false;
        if t.idled {
            t.idled = false;
            if let Some(cmd) = &t.resume {
                t.queue.push(cmd);
            }
        }
    }

    pub fn enable(&mut self) {
        if self.enabled {
            return;
        }
        debug!("timeouts enabled");
        self.enabled = true;
        for i in 0..self.timers.len() {
            self.arm(i, false);
        }
        let _ = self.conn.flush();
    }

    /// Stops the timers. Any that had gone idle get their resume command,
    /// since nothing will ever report activity for them now.
    pub fn disable(&mut self) {
        if !self.enabled {
            return;
        }
        debug!("timeouts disabled");
        self.enabled = false;
        for i in 0..self.timers.len() {
            self.disarm(i);
        }
        let _ = self.conn.flush();
    }

    /// Fires every timer that is not already idle, ignoring inhibitors.
    pub fn idle_now(&mut self) {
        debug!("going idle now");
        for i in 0..self.timers.len() {
            if !self.timers[i].idled {
                self.arm(i, true);
            }
        }
        let _ = self.conn.flush();
    }

    /// Runs pending resume commands and waits for every queued command.
    pub fn shutdown(&mut self) {
        for i in 0..self.timers.len() {
            self.disarm(i);
        }
        let _ = self.conn.flush();
        for t in &mut self.timers {
            t.queue.finish();
        }
    }

    fn on_idled(&mut self, i: usize) {
        let t = &mut self.timers[i];
        if t.idled {
            return;
        }
        debug!("idle after {}s", t.seconds);
        t.idled = true;
        if let Some(cmd) = &t.idle {
            t.queue.push(cmd);
        }
    }

    fn on_resumed(&mut self, i: usize) {
        let t = &mut self.timers[i];
        let forced = t.forced;
        if t.idled {
            debug!("active again ({}s timer)", t.seconds);
            t.idled = false;
            if let Some(cmd) = &t.resume {
                t.queue.push(cmd);
            }
        }
        if forced {
            if self.enabled {
                self.arm(i, false);
            } else {
                self.disarm(i);
            }
        }
    }
}

impl Dispatch<ExtIdleNotificationV1, usize> for Idle {
    fn event(
        state: &mut Self,
        proxy: &ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        &i: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // Events can still arrive for a notification that was just replaced.
        if state.timers[i].notification.as_ref().map(Proxy::id) != Some(proxy.id()) {
            return;
        }
        match event {
            ext_idle_notification_v1::Event::Idled => state.on_idled(i),
            ext_idle_notification_v1::Event::Resumed => state.on_resumed(i),
            _ => {}
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Idle {
    fn event(_: &mut Self, _: &WlRegistry, _: <WlRegistry as Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WlSeat, ()> for Idle {
    fn event(_: &mut Self, _: &WlSeat, _: <WlSeat as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<ExtIdleNotifierV1, ()> for Idle {
    fn event(_: &mut Self, _: &ExtIdleNotifierV1, _: <ExtIdleNotifierV1 as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
