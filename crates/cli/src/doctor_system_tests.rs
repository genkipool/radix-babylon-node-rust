use super::*;

const MEMINFO: &str = "MemTotal:       32866392 kB\nMemFree:         1000000 kB\n\
MemAvailable:   18813928 kB\nSwapTotal:       4194300 kB\nSwapFree:        4099912 kB\n";

/// A `/proc/net/tcp` table: a header, then one listener (state 0A) and one connection (01).
fn tcp(listening_port_hex: &str) -> String {
    format!(
        "  sl  local_address rem_address   st tx_queue rx_queue\n   \
         0: 00000000:{listening_port_hex} 00000000:0000 0A 00000000:00000000\n   \
         1: 0100007F:7531 0100007F:9C40 01 00000000:00000000\n"
    )
}

#[test]
fn the_clock_answer_is_read_as_timedatectl_prints_it() {
    assert_eq!(clock_finding(Some("yes\n")).level, Level::Ok);
    assert_eq!(clock_finding(Some("no\n")).id, "doctor-clock-unsynced");
    assert_eq!(clock_finding(None).id, "doctor-clock-unknown");
    assert_eq!(clock_finding(Some("maybe")).id, "doctor-clock-unknown");
}

#[test]
fn memory_is_reported_and_only_shortage_or_heavy_swap_warns() {
    let ok = memory_findings(Some(MEMINFO));
    assert_eq!(ok.len(), 1);
    assert_eq!(ok[0].level, Level::Ok);
    assert!(
        ok[0]
            .args
            .contains(&("total", Value::Decimal("31.3".to_owned()))),
        "{ok:?}"
    );
    assert!(
        ok[0]
            .args
            .contains(&("swap", Value::Decimal("0.0".to_owned()))),
        "{ok:?}"
    );

    let tight = "MemTotal: 8000000 kB\nMemAvailable: 500000 kB\nSwapTotal: 4000000 kB\nSwapFree: 1000000 kB\n";
    let ids: Vec<&str> = memory_findings(Some(tight)).iter().map(|f| f.id).collect();
    assert_eq!(
        ids,
        ["doctor-memory", "doctor-memory-low", "doctor-swap-high"]
    );

    // No swap at all is fine; unreadable or incomplete meminfo says nothing.
    assert_eq!(
        memory_findings(Some("MemTotal: 8 kB\nMemAvailable: 4 kB\n")).len(),
        1
    );
    assert_eq!(memory_findings(None), []);
    assert_eq!(memory_findings(Some("MemTotal: x kB\n")), []);
}

#[test]
fn only_a_listening_socket_on_the_port_counts() {
    // 30000 is 7530 in hex.
    let open = p2p_finding(30000, Some(&tcp("7530")), None).unwrap();
    assert_eq!(open.id, "doctor-p2p-listens");
    let six = p2p_finding(30000, Some(&tcp("0050")), Some(&tcp("7530"))).unwrap();
    assert_eq!(six.level, Level::Ok);
    // 7531 appears only as a connection, not a listener.
    let closed = p2p_finding(30001, Some(&tcp("7530")), Some("header only\n")).unwrap();
    assert_eq!(closed.id, "doctor-p2p-closed");
    assert!(p2p_finding(30000, None, None).is_none());
}

#[test]
fn the_open_files_limit_is_the_soft_one() {
    let limits = |soft: &str| {
        format!(
            "Limit                     Soft Limit           Hard Limit           Units\n\
             Max open files            {soft}                65536                files\n"
        )
    };
    assert_eq!(
        open_files_finding(7, Some(&limits("65536"))).level,
        Level::Ok
    );
    let low = open_files_finding(7, Some(&limits("1024")));
    assert_eq!(low.id, "doctor-files-low");
    assert!(
        low.args
            .contains(&("limit", Value::Text("1024".to_owned())))
    );
    let unlimited = open_files_finding(7, Some(&limits("unlimited")));
    assert!(
        unlimited
            .args
            .contains(&("limit", Value::Text("unlimited".to_owned())))
    );
    assert_eq!(open_files_finding(7, None).id, "doctor-files-unknown");
    assert_eq!(
        open_files_finding(7, Some("nothing here")).id,
        "doctor-files-unknown"
    );
}

#[test]
fn memory_reads_with_the_decimal_mark_only_in_text() {
    let es = radixd_i18n::Catalog::new(radixd_i18n::Lang::Es).unwrap();
    let info = "MemTotal: 32768000 kB\nMemAvailable: 8000000 kB\n";
    let found = memory_findings(Some(info));
    let args: Vec<(&str, radixd_i18n::Arg<'_>)> =
        found[0].args.iter().map(|(k, v)| (*k, v.arg())).collect();
    assert!(es.text(found[0].id, &args).contains("31,2 GiB"));
    assert_eq!(found[0].args[0].1.as_str(), "31.2");
}

fn peers_body(types: &[&str]) -> String {
    let channels: Vec<String> = types
        .iter()
        .map(|t| format!(r#"{{"type":"{t}"}}"#))
        .collect();
    format!(
        r#"{{"peers":[{{"channels":[{}]}},{{}}]}}"#,
        channels.join(",")
    )
}

#[test]
fn a_mainnet_node_nobody_reaches_is_warned_a_test_network_only_counted() {
    let unreached = peers_body(&["OUT", "OUT", "OTHER"]);
    let w = peers_finding(30000, true, Some(&unreached)).unwrap();
    assert_eq!((w.level, w.id), (Level::Warning, "doctor-p2p-no-inbound"));
    assert!(w.args.contains(&("out", Value::Text("2".to_owned()))));
    let stokenet = peers_finding(30000, false, Some(&unreached)).unwrap();
    assert_eq!(
        (stokenet.level, stokenet.id),
        (Level::Ok, "doctor-p2p-peers")
    );
    let reached = peers_finding(30000, true, Some(&peers_body(&["IN", "OUT"]))).unwrap();
    assert_eq!(reached.level, Level::Ok);
    assert!(reached.args.contains(&("in", Value::Text("1".to_owned()))));
    let alone = peers_finding(30000, true, Some(&peers_body(&[]))).unwrap();
    assert_eq!(alone.level, Level::Ok);
    assert_eq!(peers_finding(30000, true, None), None);
    assert_eq!(peers_finding(30000, true, Some("not json")), None);
    assert_eq!(peers_finding(30000, true, Some("{}")), None);
}
