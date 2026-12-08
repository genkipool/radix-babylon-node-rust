//! The machine-level checks of `doctor`: clock, memory and swap, the P2P port and the Java
//! node's open-files limit. Pure functions over what `/proc` and `timedatectl` say, so they are
//! tested without a machine.

use crate::doctor_cmd::{Finding, Level, Value, finding};

/// The ledger store keeps many files open; the stock babylon-node unit sets this limit.
pub(crate) const MIN_OPEN_FILES: u64 = 65_536;
/// Below this share of memory still available, a warning.
const MIN_AVAILABLE_PERCENT: u64 = 10;
/// Above this share of swap in use, a warning: a swapping node falls behind in consensus.
const MAX_SWAP_USED_PERCENT: u64 = 50;

/// The check on clock synchronisation, from `timedatectl show -p NTPSynchronized --value`.
pub(crate) fn clock_finding(answer: Option<&str>) -> Finding {
    match answer.map(str::trim) {
        Some("yes") => finding(Level::Ok, "doctor-clock-synced", &[]),
        Some("no") => finding(Level::Warning, "doctor-clock-unsynced", &[]),
        _ => finding(Level::Warning, "doctor-clock-unknown", &[]),
    }
}

/// One `/proc/meminfo` value in kB.
fn meminfo_kb(text: &str, key: &str) -> Option<u64> {
    text.lines().find_map(|l| {
        let (k, rest) = l.split_once(':')?;
        (k == key).then(|| rest.split_whitespace().next()?.parse().ok())?
    })
}

/// The checks on memory and swap, from `/proc/meminfo`. Nothing when it cannot be read.
pub(crate) fn memory_findings(meminfo: Option<&str>) -> Vec<Finding> {
    let Some(text) = meminfo else {
        return Vec::new();
    };
    let (Some(total), Some(available)) = (
        meminfo_kb(text, "MemTotal"),
        meminfo_kb(text, "MemAvailable"),
    ) else {
        return Vec::new();
    };
    let swap_total = meminfo_kb(text, "SwapTotal").unwrap_or(0);
    let swap_used = swap_total.saturating_sub(meminfo_kb(text, "SwapFree").unwrap_or(swap_total));
    // GiB with one decimal, in integers (no float casts).
    let gb = |kb: u64| {
        let tenths = kb * 10 / 1_048_576;
        format!("{}.{}", tenths / 10, tenths % 10)
    };
    let args = vec![
        ("total", Value::Decimal(gb(total))),
        ("available", Value::Decimal(gb(available))),
        ("swap", Value::Decimal(gb(swap_used))),
    ];
    let with = |level, id| Finding {
        level,
        id,
        args: args.clone(),
    };
    let mut out = vec![with(Level::Ok, "doctor-memory")];
    if available * 100 < total * MIN_AVAILABLE_PERCENT {
        out.push(with(Level::Warning, "doctor-memory-low"));
    }
    if swap_total > 0 && swap_used * 100 > swap_total * MAX_SWAP_USED_PERCENT {
        out.push(with(Level::Warning, "doctor-swap-high"));
    }
    out
}

/// Whether a `/proc/net/tcp` or `tcp6` table has a socket listening on `port`.
fn listens(table: &str, port: u16) -> bool {
    let wanted = format!("{port:04X}");
    table.lines().skip(1).any(|l| {
        let mut cols = l.split_whitespace();
        let local = cols.nth(1).unwrap_or_default();
        let state = cols.nth(1).unwrap_or_default();
        state == "0A" && local.rsplit_once(':').is_some_and(|(_, p)| p == wanted)
    })
}

/// The check on the P2P port: something must listen on it, or no peer can connect. Whether the
/// firewall lets peers in cannot be seen from inside, so the sentence says to check it.
pub(crate) fn p2p_finding(port: u16, tcp: Option<&str>, tcp6: Option<&str>) -> Option<Finding> {
    if tcp.is_none() && tcp6.is_none() {
        return None;
    }
    let p = port.to_string();
    let open = [tcp, tcp6].into_iter().flatten().any(|t| listens(t, port));
    Some(if open {
        finding(Level::Ok, "doctor-p2p-listens", &[("port", &p)])
    } else {
        finding(Level::Warning, "doctor-p2p-closed", &[("port", &p)])
    })
}

/// The check on who connects to whom, from the System API's `/system/peers`: a mainnet node that
/// reaches out but that nobody reaches is likely behind a closed firewall or NAT. Small test
/// networks may leave every node without inbound peers, so there it is only counted.
pub(crate) fn peers_finding(port: u16, mainnet: bool, body: Option<&str>) -> Option<Finding> {
    let doc: serde_json::Value = serde_json::from_str(body?).ok()?;
    let (mut inbound, mut outbound) = (0_usize, 0_usize);
    for peer in doc.get("peers")?.as_array()? {
        for channel in peer
            .get("channels")
            .and_then(|c| c.as_array())
            .into_iter()
            .flatten()
        {
            match channel.get("type").and_then(|t| t.as_str()) {
                Some("IN") => inbound += 1,
                Some("OUT") => outbound += 1,
                _ => {}
            }
        }
    }
    let (i, o, p) = (inbound.to_string(), outbound.to_string(), port.to_string());
    let args = [
        ("in", i.as_str()),
        ("out", o.as_str()),
        ("port", p.as_str()),
    ];
    Some(if mainnet && inbound == 0 && outbound > 0 {
        finding(Level::Warning, "doctor-p2p-no-inbound", &args)
    } else {
        finding(Level::Ok, "doctor-p2p-peers", &args)
    })
}

/// The check on the Java node's open-files limit, from `/proc/<pid>/limits`.
pub(crate) fn open_files_finding(pid: u32, limits: Option<&str>) -> Finding {
    let soft = limits.and_then(|t| {
        t.lines()
            .map(str::split_whitespace)
            .find_map(|mut words| {
                // The kernel's row label, compared word by word: `Max open files <soft> ...`.
                let label = [words.next(), words.next(), words.next()];
                (label == [Some("Max"), Some("open"), Some("files")]).then(|| words.next())?
            })
            .map(|v| {
                if v == "unlimited" {
                    Some(u64::MAX)
                } else {
                    v.parse().ok()
                }
            })?
    });
    let min = MIN_OPEN_FILES.to_string();
    match soft {
        None => finding(
            Level::Warning,
            "doctor-files-unknown",
            &[("pid", &pid.to_string())],
        ),
        Some(n) if n < MIN_OPEN_FILES => finding(
            Level::Warning,
            "doctor-files-low",
            &[("limit", &n.to_string()), ("min", &min)],
        ),
        Some(n) => {
            let shown = if n == u64::MAX {
                "unlimited".to_owned()
            } else {
                n.to_string()
            };
            finding(Level::Ok, "doctor-files-ok", &[("limit", &shown)])
        }
    }
}

#[cfg(test)]
#[path = "doctor_system_tests.rs"]
mod tests;
