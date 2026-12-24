//! The supervisor's decisions about the Java node it runs as a child.
//!
//! Pure: time comes in as milliseconds since the supervisor started, events come in as values, and
//! what to do comes out as an [`Action`]. The process shell (`radixd run`) only carries them out.
//!
//! Rules:
//! - A node that is booting is never killed: replaying a WAL or a one-shot recompression can take
//!   hours, and killing it would start the same work again.
//! - Once the node has been `UP`, a health endpoint that stays unreachable past `hang_after` means
//!   it hangs, and it is restarted.
//! - `SYNCING` and `OUT_OF_SYNC` are reported, never acted on: a restart does not make a node sync.
//! - A child that exits is started again after an exponential wait; a run that stayed up for
//!   `stable_after` resets the wait.
//! - Shutdown asks the child to stop, and kills it only after `stop_grace`.
//! - The operator may stop the child and keep the supervisor (held: nothing restarts it), start
//!   it again, or restart it; an asked restart starts at once and is not counted as a failure.
#![warn(missing_docs)]
#![deny(clippy::pedantic)]

mod env_file;
mod health;

pub use env_file::{EnvFileError, parse_env_file};
pub use health::{Health, health_status, parse_health};

/// Tunables, all in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Policy {
    /// First wait before a restart.
    pub backoff_base_ms: u64,
    /// Longest wait before a restart.
    pub backoff_max_ms: u64,
    /// A run that lasted this long resets the wait.
    pub stable_after_ms: u64,
    /// Unreachable for this long after having been `UP` means hung.
    pub hang_after_ms: u64,
    /// How long a stopping child gets before it is killed.
    pub stop_grace_ms: u64,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            backoff_base_ms: 1_000,
            backoff_max_ms: 60_000,
            stable_after_ms: 600_000,
            hang_after_ms: 600_000,
            stop_grace_ms: 60_000,
        }
    }
}

/// Something that happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// The child was started.
    Started {
        /// When, in milliseconds since the supervisor started.
        at: u64,
    },
    /// A health probe answered (or did not).
    Probe {
        /// When, in milliseconds since the supervisor started.
        at: u64,
        /// What the probe found.
        health: Health,
    },
    /// The child exited by itself.
    Exited {
        /// When, in milliseconds since the supervisor started.
        at: u64,
    },
    /// The operator or systemd asked the supervisor to stop.
    ShutdownRequested {
        /// When, in milliseconds since the supervisor started.
        at: u64,
    },
    /// The operator asked to restart the child now.
    RestartRequested {
        /// When, in milliseconds since the supervisor started.
        at: u64,
    },
    /// The operator asked to stop the child and keep it stopped.
    HoldRequested {
        /// When, in milliseconds since the supervisor started.
        at: u64,
    },
    /// The operator asked to start a held child again.
    ResumeRequested {
        /// When, in milliseconds since the supervisor started.
        at: u64,
    },
    /// Time passed with nothing else happening (the shell ticks).
    Tick {
        /// When, in milliseconds since the supervisor started.
        at: u64,
    },
}

/// What the shell should do now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Nothing.
    Nothing,
    /// Start the child when `at` is reached.
    StartAt {
        /// When, in milliseconds since the supervisor started.
        at: u64,
    },
    /// Ask the child to stop (SIGTERM); it is being restarted because it hung.
    StopHung,
    /// Ask the child to stop (SIGTERM) for shutdown.
    Stop,
    /// Kill the child (SIGKILL): it did not stop within the grace.
    Kill,
    /// The child is gone and shutdown was asked: exit.
    Exit,
}

/// What follows once a stopping child has exited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterStop {
    /// Start it again after the usual wait (it hung).
    Restart,
    /// Start it again at once (the operator asked for a restart).
    StartNow,
    /// Keep it stopped until the operator starts it.
    Hold,
    /// Exit the supervisor (shutdown).
    Exit,
}

/// Where the child stands, as `status` shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Not running; started again at `start_at`.
    Waiting {
        /// When it starts again, in milliseconds since the supervisor started.
        start_at: u64,
    },
    /// Running; never seen `UP` yet in this run.
    Booting,
    /// Running and has been `UP` in this run.
    Running {
        /// The last health probe's answer.
        last: Health,
    },
    /// Asked to stop.
    Stopping {
        /// When it was asked, in milliseconds since the supervisor started.
        since: u64,
        /// What follows once it has exited.
        then: AfterStop,
    },
    /// Stopped by the operator; started again only when asked.
    Held,
    /// Shut down for good.
    Stopped,
}

/// The supervisor's memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Supervisor {
    policy: Policy,
    phase: Phase,
    run_started_at: u64,
    last_answer_at: u64,
    streak: u32,
    restarts: u64,
}

impl Supervisor {
    /// A supervisor whose child should start right away.
    #[must_use]
    pub fn new(policy: Policy) -> Self {
        Self {
            policy,
            phase: Phase::Waiting { start_at: 0 },
            run_started_at: 0,
            last_answer_at: 0,
            streak: 0,
            restarts: 0,
        }
    }

    /// The current phase.
    #[must_use]
    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// Changes how long a stop waits before killing the child (a reload). A stop under way
    /// counts the new grace from its own start.
    pub fn set_stop_grace_ms(&mut self, ms: u64) {
        self.policy.stop_grace_ms = ms;
    }

    /// How many times the child was started again after the first start.
    #[must_use]
    pub fn restarts(&self) -> u64 {
        self.restarts
    }

    /// Takes in one event and says what to do.
    pub fn on(&mut self, event: Event) -> Action {
        match event {
            Event::Started { at } => {
                self.phase = Phase::Booting;
                self.run_started_at = at;
                self.last_answer_at = at;
                Action::Nothing
            }
            Event::Probe { at, health } => self.on_probe(at, health),
            Event::Exited { at } => self.on_exit(at),
            Event::ShutdownRequested { at } => self.on_shutdown(at),
            Event::RestartRequested { at } => self.on_operator_stop(at, AfterStop::StartNow),
            Event::HoldRequested { at } => self.on_operator_stop(at, AfterStop::Hold),
            Event::ResumeRequested { at } => self.on_resume(at),
            Event::Tick { at } => self.on_tick(at),
        }
    }

    fn on_probe(&mut self, at: u64, health: Health) -> Action {
        if health != Health::Unreachable {
            self.last_answer_at = at;
        }
        match (self.phase, health) {
            (Phase::Booting, Health::Up) => self.phase = Phase::Running { last: Health::Up },
            (Phase::Running { .. }, Health::Unreachable) => return self.check_hang(at),
            (Phase::Running { .. }, h) => self.phase = Phase::Running { last: h },
            _ => {}
        }
        Action::Nothing
    }

    fn check_hang(&mut self, at: u64) -> Action {
        if at.saturating_sub(self.last_answer_at) < self.policy.hang_after_ms {
            return Action::Nothing;
        }
        self.phase = Phase::Stopping {
            since: at,
            then: AfterStop::Restart,
        };
        Action::StopHung
    }

    fn on_exit(&mut self, at: u64) -> Action {
        match self.phase {
            Phase::Stopping {
                then: AfterStop::Exit,
                ..
            } => {
                self.phase = Phase::Stopped;
                return Action::Exit;
            }
            Phase::Stopping {
                then: AfterStop::Hold,
                ..
            } => {
                self.phase = Phase::Held;
                return Action::Nothing;
            }
            Phase::Stopping {
                then: AfterStop::StartNow,
                ..
            } => {
                self.phase = Phase::Waiting { start_at: at };
                return Action::StartAt { at };
            }
            _ => {}
        }
        if at.saturating_sub(self.run_started_at) >= self.policy.stable_after_ms {
            self.streak = 0;
        }
        let wait = self
            .policy
            .backoff_base_ms
            .saturating_mul(1u64 << self.streak.min(32))
            .min(self.policy.backoff_max_ms);
        self.streak = self.streak.saturating_add(1);
        self.restarts += 1;
        let start_at = at.saturating_add(wait);
        self.phase = Phase::Waiting { start_at };
        Action::StartAt { at: start_at }
    }

    fn on_shutdown(&mut self, at: u64) -> Action {
        match self.phase {
            Phase::Waiting { .. } | Phase::Held | Phase::Stopped => {
                self.phase = Phase::Stopped;
                Action::Exit
            }
            Phase::Stopping { since, .. } => {
                self.phase = Phase::Stopping {
                    since,
                    then: AfterStop::Exit,
                };
                Action::Nothing
            }
            Phase::Booting | Phase::Running { .. } => {
                self.phase = Phase::Stopping {
                    since: at,
                    then: AfterStop::Exit,
                };
                Action::Stop
            }
        }
    }

    /// A restart (`StartNow`) or a hold (`Hold`) the operator asked for. A shutdown under way
    /// wins over both; otherwise the latest wish decides what follows the stop.
    fn on_operator_stop(&mut self, at: u64, then: AfterStop) -> Action {
        match self.phase {
            Phase::Booting | Phase::Running { .. } => {
                self.phase = Phase::Stopping { since: at, then };
                Action::Stop
            }
            Phase::Stopping {
                then: AfterStop::Exit,
                ..
            }
            | Phase::Stopped => Action::Nothing,
            Phase::Stopping { since, .. } => {
                self.phase = Phase::Stopping { since, then };
                Action::Nothing
            }
            Phase::Waiting { .. } | Phase::Held => match then {
                AfterStop::Hold => {
                    self.phase = Phase::Held;
                    Action::Nothing
                }
                _ => self.start_now(at),
            },
        }
    }

    fn on_resume(&mut self, at: u64) -> Action {
        match self.phase {
            Phase::Held => self.start_now(at),
            Phase::Stopping {
                since,
                then: AfterStop::Hold,
            } => {
                self.phase = Phase::Stopping {
                    since,
                    then: AfterStop::StartNow,
                };
                Action::Nothing
            }
            _ => Action::Nothing,
        }
    }

    fn start_now(&mut self, at: u64) -> Action {
        self.phase = Phase::Waiting { start_at: at };
        Action::StartAt { at }
    }

    fn on_tick(&mut self, at: u64) -> Action {
        match self.phase {
            Phase::Stopping { since, .. }
                if at.saturating_sub(since) >= self.policy.stop_grace_ms =>
            {
                Action::Kill
            }
            Phase::Waiting { start_at } if at >= start_at => Action::StartAt { at: start_at },
            _ => Action::Nothing,
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod operator_tests;
