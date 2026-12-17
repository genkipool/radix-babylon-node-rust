//! `radixd run`: carries out the supervisor's decisions on a real child process.
//!
//! Thin by design: what to do is decided in `radixd-supervisor`; this module only starts the
//! process, probes its health, forwards SIGTERM/SIGINT and reports. The child's own output goes
//! where `radixd`'s goes (the journal under systemd).

use std::process::{Child, Command};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use radix_babylon_node_rust::{Launch, Outcome, exit};
use radixd_i18n::{Arg, Catalog};
use radixd_supervisor::{Action, Event, Health, Policy, Supervisor, parse_health};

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
    let socket = config.admin_socket();
    let stop = Arc::new(AtomicBool::new(false));
    let reload = Arc::new(AtomicBool::new(false));
    let signals = [
        (signal_hook::consts::SIGTERM, &stop),
        (signal_hook::consts::SIGINT, &stop),
        (signal_hook::consts::SIGHUP, &reload),
    ];
    for (signal, flag) in signals {
        if signal_hook::flag::register(signal, Arc::clone(flag)).is_err() {
            return Outcome {
                code: exit::CRITICAL,
                stdout: String::new(),
                stderr: format!("{}\n", catalog.text("run-no-signals", &[])),
            };
        }
    }
    let admin = match crate::admin_server::AdminServer::bind(socket) {
        Ok(a) => a,
        Err(_) => {
            return Outcome {
                code: exit::CRITICAL,
                stdout: String::new(),
                stderr: format!(
                    "{}\n",
                    catalog.text("run-no-socket", &[("socket", Arg::Text(socket))])
                ),
            };
        }
    };
    // The node's `.config` names its API ports; unreadable, the node's defaults apply.
    let node_config = (config.java.config_file.as_deref())
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default();
    let metrics: crate::metrics_server::SharedStatus = std::sync::Arc::default();
    if config.metrics_enabled() {
        let bind = config.metrics_bind();
        let url = radix_babylon_node_rust::node_metrics_url(&node_config);
        let id = match crate::metrics_server::start(bind, url, Arc::clone(&metrics)) {
            Ok(()) => "run-metrics",
            // Not fatal: supervising the node matters more than being scraped.
            Err(_) => "run-no-metrics",
        };
        eprintln!("radixd: {}", catalog.text(id, &[("bind", Arg::Text(bind))]));
    }
    let index = crate::index_service::start_reported(config, &node_config, catalog);
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(PROBE_TIMEOUT))
        .build()
        .into();
    let policy = Policy {
        stop_grace_ms: launch.stop_grace_ms,
        ..Policy::default()
    };
    // Declared before the runner, so the index stops (when dropped) after the node.
    Runner {
        launch,
        catalog,
        index: index.as_ref(),
        agent,
        supervisor: Supervisor::new(policy),
        child: None,
        epoch: Instant::now(),
        next_probe: 0,
        last_health: None,
        admin,
        metrics,
        path,
        started: config.clone(),
        current: config.clone(),
        pending_restart: Vec::new(),
        health_url: launch.health_url.clone(),
    }
    .run(&stop, &reload)
}

fn done() -> Outcome {
    Outcome {
        code: exit::OK,
        stdout: String::new(),
        stderr: String::new(),
    }
}

struct Runner<'a> {
    launch: &'a Launch,
    catalog: &'a Catalog,
    index: Option<&'a crate::index_service::IndexService>,
    agent: ureq::Agent,
    supervisor: Supervisor,
    child: Option<Child>,
    epoch: Instant,
    next_probe: u64,
    last_health: Option<Health>,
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
                .last_health
                .map(|h| radixd_admin_core::health_name(h).to_owned()),
            pid: self.child.as_ref().map(Child::id),
            restarts: self.supervisor.restarts(),
            uptime_seconds: radix_babylon_node_rust::service_rules::uptime_seconds(at),
            pending_restart: self.pending_restart.clone(),
        }
    }

    fn say(&self, id: &str, args: &[(&str, Arg<'_>)]) {
        eprintln!("radixd: {}", self.catalog.text(id, args));
    }

    fn run(mut self, stop: &AtomicBool, reload: &AtomicBool) -> Outcome {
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
            self.index.inspect(|i| i.report(self.catalog));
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
        let read = |p: &str| {
            std::fs::read_to_string(p)
                .map_err(|e| radix_babylon_node_rust::service_rules::read_error_of(e.kind()))
        };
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
        self.health_url = new.health_url().to_owned();
        self.supervisor
            .set_stop_grace_ms(radix_babylon_node_rust::service_rules::grace_ms(
                new.stop_grace_seconds(),
            ));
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
        if let Some(child) = self.child.as_mut()
            && matches!(child.try_wait(), Ok(Some(_)))
        {
            self.child = None;
            // A node that is not running has no health: the last answer belonged to it.
            self.last_health = None;
            return Some(Event::Exited { at });
        }
        if !radix_babylon_node_rust::service_rules::probe_due(
            self.child.is_some(),
            at,
            self.next_probe,
        ) {
            return None;
        }
        self.next_probe = radix_babylon_node_rust::service_rules::next_probe_after(at);
        let health = self.probe();
        if radix_babylon_node_rust::service_rules::health_changed(
            self.last_health.as_ref(),
            &health,
        ) {
            self.last_health = Some(health);
            self.say(
                "run-health",
                &[("status", Arg::Text(radixd_admin_core::health_name(health)))],
            );
        }
        Some(Event::Probe { at, health })
    }

    fn probe(&self) -> Health {
        match self.agent.get(&self.health_url).call() {
            Ok(mut response) => response
                .body_mut()
                .read_to_string()
                .map_or(Health::Unknown, |b| parse_health(&b)),
            Err(_) => Health::Unreachable,
        }
    }

    /// Carries out one action; true when the supervisor should exit.
    fn act(&mut self, action: Action, at: u64) -> bool {
        match action {
            Action::Nothing => {}
            Action::StartAt { at: when } if at >= when && self.child.is_none() => self.start(at),
            Action::StartAt { at: when } => {
                let restarts = self.supervisor.restarts();
                if let Some(seconds) = radix_babylon_node_rust::service_rules::restart_wait_seconds(
                    restarts,
                    self.child.is_some(),
                    at,
                    when,
                ) {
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
                self.say("run-hung", &[]);
                self.signal_term();
            }
            Action::Stop => {
                self.say("run-stopping", &[]);
                self.signal_term();
            }
            Action::Kill => {
                if let Some(child) = self.child.as_mut()
                    && child.kill().is_ok()
                {
                    self.say("run-killed", &[]);
                }
            }
            Action::Exit => return true,
        }
        false
    }

    fn start(&mut self, at: u64) {
        if !self.stock_wal_layout() {
            // Counts as an exit: the back-off applies, and the operator is told what to fix.
            let _ = self.supervisor.on(Event::Started { at });
            let action = self.supervisor.on(Event::Exited { at });
            let _ = self.act(action, at);
            return;
        }
        let spawned = Command::new(&self.launch.program)
            .args(&self.launch.args)
            .current_dir(&self.launch.cwd)
            .envs(self.launch.env.iter().map(|(k, v)| (k, v)))
            .spawn();
        match spawned {
            Ok(child) => {
                self.say("run-started", &[("pid", Arg::Count(u64::from(child.id())))]);
                self.child = Some(child);
                self.next_probe = radix_babylon_node_rust::service_rules::next_probe_after(at);
                self.last_health = None;
                let _ = self.supervisor.on(Event::Started { at });
            }
            Err(e) => {
                // The reason, so the operator knows what to fix: a missing file or folder, or
                // one the service user may not open (as in a distribution inside another
                // node's private folder).
                let reason = self.catalog.text(
                    radix_babylon_node_rust::service_rules::start_failure_reason(e.kind()),
                    &[],
                );
                self.say(
                    "run-cannot-start",
                    &[
                        ("program", Arg::Text(&self.launch.program)),
                        ("reason", Arg::Text(&reason)),
                    ],
                );
                // Counts as an exit, so the back-off applies to a missing or broken binary too.
                let _ = self.supervisor.on(Event::Started { at });
                let action = self.supervisor.on(Event::Exited { at });
                let _ = self.act(action, at);
            }
        }
    }

    /// Moves write-ahead logs an earlier fork build left in `state_manager/wal` back to where
    /// every build replays them (see `wal_layout`). False, said, when a log is in both places
    /// or another process has the database open.
    fn stock_wal_layout(&self) -> bool {
        let Some(ledger) = self
            .current
            .java
            .config_file
            .as_deref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|text| radix_babylon_node_rust::wal_layout::ledger_of(&text))
        else {
            return true; // no ledger named: the node itself will say what is missing
        };
        match radix_babylon_node_rust::wal_layout::stock_wal_layout(std::path::Path::new(&ledger)) {
            Ok(0) => true,
            Ok(n) => {
                self.say("run-wal-moved", &[("count", Arg::Count(n as u64))]);
                true
            }
            Err(e) => {
                let id = if e.kind() == std::io::ErrorKind::ResourceBusy {
                    "run-wal-in-use"
                } else {
                    "run-wal-conflict"
                };
                self.say(id, &[("path", Arg::Text(&ledger))]);
                false
            }
        }
    }

    fn signal_term(&self) {
        if let Some(child) = self.child.as_ref() {
            let pid = rustix::process::Pid::from_child(child);
            let _ = rustix::process::kill_process(pid, rustix::process::Signal::TERM);
        }
    }
}
