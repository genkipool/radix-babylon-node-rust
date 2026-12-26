//! `radixd run`: carries out the supervisor's decisions on a real child process.
//!
//! Thin by design: what to do is decided in `radixd-supervisor`; this module only starts the
//! process, probes its health, forwards SIGTERM/SIGINT and reports. The child's own output goes
//! where `radixd`'s goes (the journal under systemd).

use std::process::Child;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use radix_babylon_node_rust::service_log::say;
use radix_babylon_node_rust::{Launch, Outcome, ReadError, exit, service_rules};
use radixd_i18n::{Arg, Catalog};
use radixd_supervisor::{Action, Event, Phase, Policy, Supervisor, parse_health};
use service_rules::Probed;

#[path = "shell_node.rs"]
mod node;
#[path = "shell_ops.rs"]
mod ops;

const TICK: Duration = Duration::from_millis(500);
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// Runs the node until SIGTERM or SIGINT, then stops it and returns.
pub(crate) fn run(
    launch: &Launch,
    config: &radixd_config::Config,
    path: &str,
    catalog: &Catalog,
) -> Outcome {
    let version = Arg::Text(env!("CARGO_PKG_VERSION"));
    say(catalog, "run-version", &[("version", version)]);
    let socket = config.admin_socket();
    let stop = Arc::new(AtomicBool::new(false));
    let reload = Arc::new(AtomicBool::new(false));
    let signals = [
        (signal_hook::consts::SIGTERM, &stop),
        (signal_hook::consts::SIGINT, &stop),
        (signal_hook::consts::SIGHUP, &reload),
    ];
    for (signal, flag) in signals {
        if let Err(e) = signal_hook::flag::register(signal, Arc::clone(flag)) {
            let reason = e.to_string();
            let args = [("reason", Arg::Text(&reason))];
            return Outcome::refused(exit::CRITICAL, catalog, "run-no-signals", &args);
        }
    }
    let admin = match crate::admin_server::AdminServer::bind(socket) {
        Ok(a) => a,
        Err(e) => {
            let reason = e.to_string();
            let args = [
                ("socket", Arg::Text(socket)),
                ("reason", Arg::Text(&reason)),
            ];
            let id = match e.kind() {
                std::io::ErrorKind::AddrInUse => "run-socket-taken",
                _ => "run-no-socket",
            };
            return Outcome::refused(exit::CRITICAL, catalog, id, &args);
        }
    };
    // The node's `.config` names its API ports; unreadable, the node's defaults apply.
    let node_config = (config.java.config_file())
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default();
    let metrics: crate::metrics_server::SharedStatus = std::sync::Arc::default();
    if config.metrics_enabled() {
        let bind = config.metrics_bind();
        let url = radix_babylon_node_rust::read_properties(&node_config).metrics_url();
        let hosts = radixd_admin_core::HostRule::new(config.metrics_hosts());
        let (id, reason) =
            match crate::metrics_server::start(bind, url, Arc::clone(&metrics), hosts) {
                Ok(()) => ("run-metrics", String::new()),
                // Not fatal: supervising the node matters more than being scraped.
                Err(e) => ("run-no-metrics", e.to_string()),
            };
        let args = [("bind", Arg::Text(bind)), ("reason", Arg::Text(&reason))];
        say(catalog, id, &args);
    }
    let node_config = config.java.config_file().map(Into::into);
    let index = crate::index_keep::Index::start(config, node_config, catalog);
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(PROBE_TIMEOUT))
        .build()
        .into();
    let policy = Policy {
        stop_grace_ms: launch.stop_grace_ms,
        ..Policy::default()
    };
    let mut runner = Runner {
        launch,
        catalog,
        index,
        agent,
        supervisor: Supervisor::new(policy),
        child: None,
        forced: false,
        epoch: Instant::now(),
        next_probe: 0,
        last_probe: None,
        answered: false,
        silent_at: None,
        held: false,
        failed_start: None,
        admin,
        metrics,
        path,
        started: config.clone(),
        current: config.clone(),
        pending_restart: Vec::new(),
        health_url: launch.health_url.clone(),
    };
    let outcome = runner.run(&stop, &reload);
    runner.tell_logs_left();
    // The index stops after the node.
    runner.index.stop();
    say(catalog, "run-stopped", &[]);
    outcome
}

fn done() -> Outcome {
    Outcome::out(exit::OK, String::new())
}

struct Runner<'a> {
    launch: &'a Launch,
    catalog: &'a Catalog,
    index: crate::index_keep::Index,
    agent: ureq::Agent,
    supervisor: Supervisor,
    child: Option<Child>,
    /// Whether radixd has killed this child, past the stop's grace.
    forced: bool,
    epoch: Instant,
    next_probe: u64,
    last_probe: Option<Probed>,
    /// Whether this child has ever answered a probe with its health.
    answered: bool,
    /// When to say that this child has never told its health; none once said.
    silent_at: Option<u64>,
    /// Whether the node was held at the last look.
    held: bool,
    /// The failed start told last, and when; none once the node has started.
    failed_start: Option<(String, u64)>,
    admin: crate::admin_server::AdminServer,
    metrics: crate::metrics_server::SharedStatus,
    path: &'a str,
    /// The settings the node was started with, and the ones in use after hot reloads.
    started: radixd_config::Config,
    current: radixd_config::Config,
    pending_restart: Vec<String>,
    health_url: String,
}

impl Runner<'_> {
    fn now(&self) -> u64 {
        u64::try_from(self.epoch.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn status(&self, at: u64) -> radixd_admin_core::Status {
        radixd_admin_core::Status {
            schema: radixd_admin_core::SCHEMA,
            version: env!("CARGO_PKG_VERSION").to_owned(),
            phase: radixd_admin_core::phase_name(self.supervisor.phase()).to_owned(),
            health: self
                .last_probe
                .as_ref()
                .map(|p| radixd_admin_core::health_name(p.health()).to_owned()),
            pid: self.child.as_ref().map(Child::id),
            restarts: self.supervisor.restarts(),
            uptime_seconds: service_rules::uptime_seconds(at),
            pending_restart: self.pending_restart.clone(),
        }
    }

    fn say(&self, id: &str, args: &[(&str, Arg<'_>)]) {
        say(self.catalog, id, args);
    }

    fn run(&mut self, stop: &AtomicBool, reload: &AtomicBool) -> Outcome {
        let mut shutdown_sent = false;
        loop {
            let at = self.now();
            if reload.swap(false, Ordering::Relaxed) {
                self.reload();
            }
            if stop.load(Ordering::Relaxed) && !shutdown_sent {
                shutdown_sent = true;
                let action = self.supervisor.on(Event::ShutdownRequested { at });
                if self.act(action, at) {
                    return done();
                }
            }
            if let Some(event) = self.observe(at) {
                let action = self.supervisor.on(event);
                if self.act(action, at) {
                    return done();
                }
            }
            self.serve_admin(at);
            self.look_at_hold();
            self.index.tick(self.catalog);
            *self
                .metrics
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(self.status(at));
            let action = self.supervisor.on(Event::Tick { at });
            if self.act(action, at) {
                return done();
            }
            self.idle(TICK);
        }
    }

    /// Spends one tick answering the admin socket as clients arrive, instead of sleeping: a
    /// request is answered at once, not at the next tick. Returns early on a signal.
    fn idle(&mut self, tick: Duration) {
        let began = Instant::now();
        let mut left = tick;
        // Never past the tick, however many clients keep arriving.
        while !left.is_zero() && self.admin.wait(left) {
            let at = self.now();
            self.serve_admin(at);
            left = tick.saturating_sub(began.elapsed());
        }
    }

    /// Reads the file again: hot settings apply now, the rest are listed as waiting for a
    /// restart. A file that no longer checks changes nothing.
    fn reload(&mut self) {
        let read = |p: &str| std::fs::read_to_string(p).map_err(|e| ReadError::from(e.kind()));
        let vars = std::env::vars_os().collect();
        let new = match radix_babylon_node_rust::load_config(self.path, vars, self.catalog, &read) {
            Ok(checked) => checked.config,
            Err(refused) => {
                let reason = refused.stderr.trim().to_owned();
                self.say("run-reload-refused", &[("reason", Arg::Text(&reason))]);
                return;
            }
        };
        let plan = radix_babylon_node_rust::plan_reload(&self.started, &self.current, &new);
        for key in &plan.apply {
            self.say("run-reload-applied", &[("key", Arg::Text(key))]);
        }
        if self.health_url != new.health_url() {
            new.health_url().clone_into(&mut self.health_url);
            // What another address answered says nothing of this one.
            self.last_probe = None;
        }
        self.supervisor
            .set_stop_grace_ms(service_rules::grace_ms(new.stop_grace_seconds()));
        self.current = new;
        if !plan.pending_restart.is_empty() {
            let keys = plan.pending_restart.join(", ");
            self.say("run-reload-pending", &[("keys", Arg::Text(&keys))]);
        } else if plan.apply.is_empty() {
            self.say("run-reload-same", &[]);
        }
        self.pending_restart = plan.pending_restart;
    }

    /// The child's exit, or a health probe when one is due.
    fn observe(&mut self, at: u64) -> Option<Event> {
        let ended = self.child.as_mut().map(Child::try_wait);
        if let Some(Ok(Some(status))) = ended {
            self.child = None;
            self.tell_ending(status);
            // A node that is not running has no health: the last answer belonged to it.
            self.last_probe = None;
            // An earlier fork build has just written its logs in its own folder. Whatever opens
            // the database next, with radixd or without, must find them; what cannot be moved
            // is said when the node is started again, or when it is to stay stopped.
            let _ = self.stock_wal_layout();
            return Some(Event::Exited { at });
        }
        if !service_rules::probe_due(self.child.is_some(), at, self.next_probe) {
            return None;
        }
        self.next_probe = service_rules::next_probe_after(at);
        let probed = self.probe();
        let health = probed.health();
        if !(self.last_probe.as_ref()).is_some_and(|last| last.like(&probed)) {
            self.tell_health(&probed);
        }
        self.answered |= matches!(probed, Probed::Health(_));
        self.tell_silence(&probed, at);
        self.last_probe = Some(probed);
        Some(Event::Probe { at, health })
    }

    fn probe(&self) -> Probed {
        let answer = (self.agent.get(&self.health_url).call())
            .and_then(|mut response| response.body_mut().read_to_string());
        match answer {
            Ok(body) => Probed::Health(parse_health(&body)),
            Err(ureq::Error::StatusCode(status)) => Probed::Status(status),
            Err(e) => Probed::Nothing(e.to_string()),
        }
    }

    /// A node just held stays stopped, and whoever opens its database next may not be radixd.
    fn look_at_hold(&mut self) {
        let held = self.supervisor.phase() == Phase::Held;
        if held && !self.held {
            self.tell_logs_left();
        }
        self.held = held;
    }

    /// Carries out one action; true when the supervisor should exit.
    fn act(&mut self, action: Action, at: u64) -> bool {
        match action {
            Action::Nothing => {}
            Action::StartAt { at: when } if at >= when && self.child.is_none() => self.start(at),
            Action::StartAt { at: when } => {
                let restarts = self.supervisor.restarts();
                if let Some(seconds) =
                    service_rules::restart_wait_seconds(restarts, self.child.is_some(), at, when)
                {
                    self.say(
                        "run-exited",
                        &[
                            ("seconds", Arg::Count(seconds)),
                            ("restarts", Arg::Count(self.supervisor.restarts())),
                        ],
                    );
                }
            }
            Action::StopHung => {
                let minutes = Policy::default().hang_after_ms / 60_000;
                self.say("run-hung", &[("minutes", Arg::Count(minutes))]);
                self.signal_term();
            }
            Action::Stop => {
                self.say("run-stopping", &[]);
                self.signal_term();
            }
            Action::Kill => {
                if self.kill() {
                    let seconds = u64::from(self.current.stop_grace_seconds());
                    self.say("run-killed", &[("seconds", Arg::Count(seconds))]);
                }
            }
            Action::Exit => return true,
        }
        false
    }
}

#[cfg(test)]
#[path = "shell_tests.rs"]
mod tests;
