//! radixd's own metrics in the Prometheus text format (version 0.0.4).

use crate::Status;
use std::fmt::Write as _;

/// The `Content-Type` of [`prometheus_text`]'s output.
pub const PROMETHEUS_CONTENT_TYPE: &str = "text/plain; version=0.0.4; charset=utf-8";

/// Renders `status` as Prometheus metrics, each with its `HELP` and `TYPE` lines.
#[must_use]
pub fn prometheus_text(status: &Status) -> String {
    let mut out = String::new();
    let mut metric = |name: &str, kind: &str, help: &str, sample: &str| {
        let _ = write!(
            out,
            "# HELP {name} {help}\n# TYPE {name} {kind}\n{name}{sample}\n"
        );
    };
    metric(
        "radixd_info",
        "gauge",
        "radixd's version.",
        &format!("{{version=\"{}\"}} 1", escape(&status.version)),
    );
    metric(
        "radixd_uptime_seconds",
        "gauge",
        "Seconds since radixd started.",
        &format!(" {}", status.uptime_seconds),
    );
    metric(
        "radixd_java_restarts_total",
        "counter",
        "Times radixd restarted the Java node.",
        &format!(" {}", status.restarts),
    );
    metric(
        "radixd_java_running",
        "gauge",
        "1 while the Java node's process runs.",
        &format!(" {}", u8::from(status.pid.is_some())),
    );
    metric(
        "radixd_phase",
        "gauge",
        "The supervisor's phase, as a label.",
        &format!("{{phase=\"{}\"}} 1", escape(&status.phase)),
    );
    metric(
        "radixd_pending_restart",
        "gauge",
        "Settings reloaded from the file that wait for a restart.",
        &format!(" {}", status.pending_restart.len()),
    );
    let health = status.health.as_deref().unwrap_or("none");
    metric(
        "radixd_node_health",
        "gauge",
        "The node's last health answer, as a label; none before the first probe.",
        &format!("{{health=\"{}\"}} 1", escape(health)),
    );
    out
}

/// Escapes a label value: backslash, double quote and line feed.
fn escape(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_status() -> Status {
        Status {
            schema: 1,
            version: "0.1.0".into(),
            phase: "running".into(),
            health: Some("up".into()),
            pid: Some(42),
            restarts: 3,
            uptime_seconds: 120,
            pending_restart: Vec::new(),
        }
    }

    #[test]
    fn every_metric_has_help_type_and_one_sample() {
        let text = prometheus_text(&sample_status());
        assert_eq!(
            text.lines()
                .filter(|l| !l.starts_with('#'))
                .collect::<Vec<_>>(),
            [
                "radixd_info{version=\"0.1.0\"} 1",
                "radixd_uptime_seconds 120",
                "radixd_java_restarts_total 3",
                "radixd_java_running 1",
                "radixd_phase{phase=\"running\"} 1",
                "radixd_pending_restart 0",
                "radixd_node_health{health=\"up\"} 1",
            ]
        );
        assert_eq!(text.matches("# HELP ").count(), 7);
        assert!(text.contains("# TYPE radixd_java_restarts_total counter\n"));
        assert!(text.ends_with('\n'));
    }

    #[test]
    fn a_stopped_node_and_an_unprobed_health_are_shown() {
        let mut s = sample_status();
        s.pid = None;
        s.health = None;
        let text = prometheus_text(&s);
        assert!(text.contains("\nradixd_java_running 0\n"));
        assert!(text.contains("radixd_node_health{health=\"none\"} 1"));
    }

    #[test]
    fn label_values_are_escaped() {
        assert_eq!(escape("a\\b\"c\nd"), "a\\\\b\\\"c\\nd");
    }
}
