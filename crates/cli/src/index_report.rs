//! What `radixd run` says about its index, in the operator's language.

use radixd_api_compat::public::{Budget, Proxies};

use radix_babylon_node_rust::{describe_dates, describe_tls, service_log};
use radixd_api_compat::faults::{self, About, Fault};

use super::*;
use service_log::Level;

/// Says what happened, and the API's own failures since the last call, in the operator's
/// language.
pub(super) fn tell_all(events: Vec<Event>, catalog: &Catalog) {
    for (level, line) in lines(events, &faults::due(Instant::now()), catalog) {
        service_log::tell(level, &line);
    }
}

/// What [`tell_all`] says, each line with its severity.
fn lines(events: Vec<Event>, faults: &[Fault], catalog: &Catalog) -> Vec<(Level, String)> {
    let events = events
        .into_iter()
        .map(|event| (event.level(), describe(event, catalog)));
    let faults = faults
        .iter()
        .map(|fault| (Level::Error, describe_fault(fault, catalog)));
    events.chain(faults).collect()
}

/// What failed, how often and, of answers with status 500, the first one's `trace_id`.
fn describe_fault(fault: &Fault, catalog: &Catalog) -> String {
    let why = if fault.cause.is_empty() {
        fault.what.to_owned()
    } else {
        format!("{}: {}", fault.what, fault.cause)
    };
    let args = [
        ("count", Arg::Count(fault.count)),
        ("why", Arg::Text(&why)),
        ("trace", Arg::Text(&fault.trace_id)),
    ];
    let id = match fault.about {
        About::Answer => "run-api-fault",
        About::Submission => "run-submission-fault",
    };
    catalog.text(id, &args)
}

/// What `event` means, in the catalog's language.
pub(super) fn describe(event: Event, catalog: &Catalog) -> String {
    match event {
        Event::SyncError(failure) => failure.describe(catalog),
        Event::Seeding { node_db } => {
            catalog.text("run-index-seeding", &[("node", Arg::Text(&node_db))])
        }
        Event::StillSeeding { minutes, mib } => catalog.text(
            "run-index-still-seeding",
            &[
                ("minutes", Arg::Text(&minutes.to_string())),
                ("mib", Arg::Text(&mib.to_string())),
            ],
        ),
        Event::InStep { version } => catalog.text(
            "run-index-in-step",
            &[("version", Arg::Text(&version.to_string()))],
        ),
        Event::Seeded { version, seconds } => catalog.text(
            "run-index-seeded",
            &[
                ("version", Arg::Text(&version.to_string())),
                ("minutes", Arg::Text(&seconds.div_ceil(60).to_string())),
            ],
        ),
        Event::SeedError { node_db, reason } => catalog.text(
            "run-index-seed-error",
            &[
                ("node", Arg::Text(&node_db)),
                ("reason", Arg::Text(&reason)),
            ],
        ),
        Event::NoNodeDb => catalog.text("run-index-no-node-db", &[]),
        Event::ClearedLeftovers => catalog.text("run-index-cleared-leftovers", &[]),
        Event::ClearedOtherFormat => catalog.text("run-index-cleared-other-format", &[]),
        Event::ClearError(reason) => {
            catalog.text("run-index-clear-error", &[("reason", Arg::Text(&reason))])
        }
        Event::ReopenError(reason) => {
            catalog.text("run-index-reopen-error", &[("reason", Arg::Text(&reason))])
        }
        Event::ApiStopped(reason) => {
            catalog.text("run-api-stopped", &[("reason", Arg::Text(&reason))])
        }
        Event::NewCertificate => catalog.text("run-public-new-certificate", &[]),
        Event::CertificateError { error, kept } => {
            let id = if kept {
                "run-public-certificate-kept"
            } else {
                "run-public-no-certificate"
            };
            let reason = describe_tls(&error, catalog);
            catalog.text(id, &[("reason", Arg::Text(&reason))])
        }
        Event::CertificateDates(standing) => {
            let (id, days) = describe_dates(standing);
            catalog.text(id, &[("days", Arg::Text(&days.to_string()))])
        }
    }
}

/// `[public]` while `public_http` is on.
fn public_settings(config: &radixd_config::Config) -> Option<PublicSettings> {
    let time = |ms: u32| Duration::from_millis(ms.into());
    config.public_http.then(|| PublicSettings {
        bind: config.public_bind().to_owned(),
        budget: config.public_limits().then(|| Budget {
            per_second: time(config.public_client_work_ms()),
            saved: time(config.public_client_saved_ms()),
        }),
        proxies: Proxies::new(config.trusted_proxies()),
        certificate: (config.public_certificate()).map(|(c, k)| (c.to_owned(), k.to_owned())),
    })
}

/// Where the API answers other machines and what each client gets, or why it does not.
fn describe_public(
    public: &std::io::Result<SocketAddr>,
    config: &radixd_config::Config,
    catalog: &Catalog,
) -> String {
    let work = config.public_client_work_ms().to_string();
    match public {
        Ok(address) => {
            let id = if config.public_limits() {
                "run-public"
            } else {
                "run-public-no-limits"
            };
            let bind = address.to_string();
            let scheme = match config.public_certificate() {
                Some(_) => "https",
                None => "http",
            };
            let args = [
                ("scheme", Arg::Text(scheme)),
                ("bind", Arg::Text(&bind)),
                ("work", Arg::Text(&work)),
            ];
            catalog.text(id, &args)
        }
        Err(e) => {
            let reason = e.to_string();
            let args = [
                ("bind", Arg::Text(config.public_bind())),
                ("reason", Arg::Text(&reason)),
            ];
            catalog.text("run-no-public", &args)
        }
    }
}

/// The severity of [`describe_public`]'s line.
fn public_level(public: &std::io::Result<SocketAddr>, config: &radixd_config::Config) -> Level {
    match public {
        Ok(_) if config.public_limits() => Level::Info,
        Ok(_) => Level::Warning,
        Err(_) => Level::Error,
    }
}

/// Starts the index and its API when `[index] enabled`; on failure says why and the node runs
/// without them.
pub(crate) fn start_reported(
    config: &radixd_config::Config,
    node_config: &str,
    catalog: &Catalog,
) -> Option<IndexService> {
    if !config.index_enabled() {
        return None;
    }
    let node = radix_babylon_node_rust::read_properties(node_config);
    let settings = Settings {
        network: config.network,
        dir: config.index_dir().to_owned(),
        api_bind: config.index_api_bind().to_owned(),
        api_hosts: config.index_api_hosts().to_vec(),
        api_read_threads: usize::from(config.index_api_read_threads()),
        public: public_settings(config),
        core_api: node.core_api(),
        system_api: node.system_api(),
        start: config.index_start(),
        node_db: node.state_manager_dir(),
        seeder: Seeder::this_binary(),
    };
    let dir = Arg::Text(&settings.dir);
    match start(&settings) {
        Ok(index) => {
            let bind = index.api_addr().to_string();
            let version = index
                .indexed_version()
                .map_or_else(|| "0".to_owned(), |v| v.to_string());
            let args = [
                ("dir", dir),
                ("bind", Arg::Text(&bind)),
                ("version", Arg::Text(&version)),
                ("core", Arg::Text(&settings.core_api)),
            ];
            service_log::say(catalog, "run-index", &args);
            if let Some(public) = index.public_addr() {
                let level = public_level(public, config);
                service_log::tell(level, &describe_public(public, config, catalog));
            }
            Some(index)
        }
        Err(e) => {
            let (id, reason) = match e {
                StartError::Store(r) => ("run-no-index-store", r),
                StartError::Listen(r) => ("run-no-index-api", r.to_string()),
            };
            let args = [
                ("dir", dir),
                ("bind", Arg::Text(&settings.api_bind)),
                ("reason", Arg::Text(&reason)),
            ];
            service_log::say(catalog, id, &args);
            None
        }
    }
}

/// Every event reads in each language with its values in place: no message missing, no
/// variable left unfilled, and a seed's seconds rounded up to whole minutes.
#[test]
fn every_event_is_told_in_each_language() {
    for lang in radixd_i18n::Lang::ALL {
        let catalog = Catalog::new(lang).unwrap();
        let told = |event: Event, ids: &[&str]| {
            let text = describe(event, &catalog);
            assert!(!text.starts_with("run-index-"), "{lang:?}: {text}");
            assert!(
                !text.contains("{$") && !text.contains("{ $"),
                "{lang:?}: {text}"
            );
            for id in ids {
                assert!(text.contains(id), "{lang:?}: {id} not in {text}");
            }
        };
        told(
            Event::SyncError(Failure::NoAnswer("refused".into())),
            &["refused"],
        );
        told(
            Event::Seeding {
                node_db: "/db/x".into(),
            },
            &["/db/x"],
        );
        told(
            Event::Seeded {
                version: 575_632_398,
                seconds: 61,
            },
            &["575632398", "2 min"],
        );
        told(
            Event::Seeded {
                version: 7,
                seconds: 120,
            },
            &["7", "2 min"],
        );
        told(
            Event::SeedError {
                node_db: "/db/y".into(),
                reason: "locked".into(),
            },
            &["/db/y", "locked"],
        );
        told(
            Event::StillSeeding {
                minutes: 20,
                mib: 1234,
            },
            &["20 min", "1234 MiB"],
        );
        told(
            Event::InStep {
                version: 42_835_765,
            },
            &["42835765"],
        );
        told(Event::NoNodeDb, &["db.location"]);
        told(Event::ClearedLeftovers, &[]);
        told(Event::ClearedOtherFormat, &[]);
        told(Event::ClearError("busy".into()), &["busy"]);
        told(Event::ReopenError("gone".into()), &["gone"]);
        told(Event::ApiStopped("no threads".into()), &["no threads"]);
    }
}

#[test]
fn an_api_failure_is_told_with_its_cause_its_count_and_its_trace_id() {
    let fault = |cause: &str, count| Fault {
        about: About::Answer,
        what: "index unread",
        cause: cause.into(),
        trace_id: "00-ab-01-00".into(),
        count,
    };
    for lang in radixd_i18n::Lang::ALL {
        let catalog = Catalog::new(lang).unwrap();
        let text = describe_fault(&fault("Corruption", 1), &catalog);
        assert!(text.contains(": Corruption"), "{text}");
        assert!(text.contains("00-ab-01-00"), "{text}");
        let text = describe_fault(&fault("", 37), &catalog);
        assert!(text.contains("37") && !text.contains("unread:"), "{text}");
    }
}

#[test]
fn the_public_address_is_told_in_each_language() {
    let text = "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n";
    let config = |more: &str| {
        let file = format!("{text}{more}");
        radixd_config::check(&file, []).unwrap().config
    };
    assert_eq!(public_settings(&config("")), None);
    let open =
        config("public_http = true\n[public]\nclient_work_ms = 321\nclient_saved_ms = 654\n");
    let settings = public_settings(&open).unwrap();
    assert_eq!(settings.bind, radixd_config::DEFAULT_PUBLIC_BIND);
    let budget = settings.budget.unwrap();
    assert_eq!(budget.per_second, Duration::from_millis(321));
    assert_eq!(budget.saved, Duration::from_millis(654));
    let free = config("public_http = true\n[public]\nlimits = false\n");
    assert_eq!(public_settings(&free).unwrap().budget, None);
    let at = SocketAddr::from(([192, 0, 2, 1], 5209));
    for lang in radixd_i18n::Lang::ALL {
        let catalog = Catalog::new(lang).unwrap();
        let told = describe_public(&Ok(at), &open, &catalog);
        assert!(
            told.contains("192.0.2.1:5209") && told.contains("321"),
            "{told}"
        );
        let told = describe_public(&Ok(at), &free, &catalog);
        assert!(
            told.contains("192.0.2.1:5209") && told.contains("limits = false"),
            "{told}"
        );
        let busy = Err(std::io::ErrorKind::AddrInUse.into());
        let told = describe_public(&busy, &open, &catalog);
        assert!(
            told.contains("[::]:5209") && told.contains("in use"),
            "{told}"
        );
    }
}

#[cfg(test)]
#[path = "index_report_tests.rs"]
mod wording_tests;
