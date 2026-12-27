//! What `radixd run` says about its index, in the operator's language.

use radixd_api_compat::public::{Budget, Proxies};

use radix_babylon_node_rust::service_rules::ending;
use radix_babylon_node_rust::{describe_dates, describe_tls, service_log};
use radixd_api_compat::faults::{self, About, Fault};

use super::*;
use crate::index_keep::Refused;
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

/// A failure held back this long, for one line a minute, is told with its age: it may be over.
const LATE: Duration = Duration::from_secs(5);

/// What failed, how often, how long ago when it was held back and, of answers with status 500, the first one's `trace_id`.
fn describe_fault(fault: &Fault, catalog: &Catalog) -> String {
    let cause = if fault.cause.is_empty() {
        String::new()
    } else {
        format!(": {}", fault.cause)
    };
    let args = [
        ("count", Arg::Count(fault.count)),
        ("what", Arg::Text(fault.what)),
        ("cause", Arg::Text(&cause)),
        ("trace", Arg::Text(&fault.trace_id)),
    ];
    let id = match fault.about {
        About::Answer => "run-api-fault",
        About::Submission => "run-submission-fault",
        About::Connection => "run-connection-fault",
        About::Full => "run-connections-full",
    };
    let mut text = catalog.text(id, &args);
    if fault.ago >= LATE {
        let seconds = fault.ago.as_secs().to_string();
        let args = [
            ("count", Arg::Count(fault.count)),
            ("seconds", Arg::Text(&seconds)),
        ];
        text.push(' ');
        text.push_str(&catalog.text("run-fault-ago", &args));
    }
    text
}

/// `time` in minutes, rounded up.
fn minutes(time: Duration) -> String {
    time.as_secs().div_ceil(60).to_string()
}

/// The message `id` of a failure that is tried again after the pause `again`.
fn failed_for_now(id: &str, reason: &str, again: Duration, catalog: &Catalog) -> String {
    let again = minutes(again);
    let args = [
        ("reason", Arg::Text(reason)),
        ("minutes", Arg::Text(&again)),
    ];
    catalog.text(id, &args)
}

/// What `event` means, in the catalog's language.
pub(super) fn describe(event: Event, catalog: &Catalog) -> String {
    match event {
        Event::SyncError(failure) => failure.describe(catalog),
        Event::Waiting { node_db } => {
            catalog.text("run-index-waiting", &[("node", Arg::Text(&node_db))])
        }
        Event::NotFed { node } => catalog.text("run-index-not-fed", &[("node", Arg::Text(&node))]),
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
        Event::CatchingUp { version, rate } => catalog.text(
            "run-index-catching-up",
            &[
                ("version", Arg::Text(&version.to_string())),
                ("rate", Arg::Text(&rate.to_string())),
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
        Event::SeedError {
            node_db,
            reason,
            again,
        } => {
            let reason = match reason {
                seed::Reason::Said(text) => text,
                seed::Reason::Ended(status) => {
                    let (id, number) = ending(status, false);
                    catalog.text(id, &[("number", Arg::Text(&number.to_string()))])
                }
            };
            let args = [
                ("node", Arg::Text(&node_db)),
                ("reason", Arg::Text(&reason)),
                ("minutes", Arg::Text(&minutes(again))),
            ];
            catalog.text("run-index-seed-error", &args)
        }
        Event::NoNodeDb => catalog.text("run-index-no-node-db", &[]),
        Event::ClearedLeftovers => catalog.text("run-index-cleared-leftovers", &[]),
        Event::ClearedOtherFormat => catalog.text("run-index-cleared-other-format", &[]),
        Event::Refilling { version, dir } => {
            let version = version.to_string();
            let args = [("version", Arg::Text(&version)), ("dir", Arg::Text(&dir))];
            catalog.text("run-index-refilling", &args)
        }
        Event::ClearError { reason, again } => {
            failed_for_now("run-index-clear-error", &reason, again, catalog)
        }
        Event::ReopenError { reason, again } => {
            failed_for_now("run-index-reopen-error", &reason, again, catalog)
        }
        Event::ApiStopped(reason) => {
            catalog.text("run-api-stopped", &[("reason", Arg::Text(&reason))])
        }
        Event::PublicOpen {
            address,
            https,
            work,
        } => describe_public(address, https, work, catalog),
        Event::NoPublic {
            bind,
            reason,
            again,
        } => {
            let args = [
                ("bind", Arg::Text(&bind)),
                ("reason", Arg::Text(&reason)),
                ("minutes", Arg::Text(&minutes(again))),
            ];
            catalog.text("run-no-public", &args)
        }
        Event::CertificateRestored => catalog.text("run-public-certificate-restored", &[]),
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

/// Where the API answers other machines and what each client gets.
fn describe_public(
    address: SocketAddr,
    https: bool,
    work: Option<Duration>,
    catalog: &Catalog,
) -> String {
    let id = match work {
        Some(_) => "run-public",
        None => "run-public-no-limits",
    };
    let bind = address.to_string();
    let work = work.unwrap_or_default().as_millis().to_string();
    let args = [
        ("scheme", Arg::Text(if https { "https" } else { "http" })),
        ("bind", Arg::Text(&bind)),
        ("work", Arg::Text(&work)),
    ];
    catalog.text(id, &args)
}

/// Starts the index and its API, saying where they are; on failure the node runs without them.
///
/// # Errors
/// Why it did not start, for the log.
pub(crate) fn start_reported(
    config: &radixd_config::Config,
    node_config: &str,
    catalog: &Catalog,
) -> Result<Option<IndexService>, Refused> {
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
    match start(&settings) {
        Ok(index) => {
            let bind = index.api_addr().to_string();
            let version = index
                .indexed_version()
                .map_or_else(|| "0".to_owned(), |v| v.to_string());
            let args = [
                ("dir", Arg::Text(&settings.dir)),
                ("bind", Arg::Text(&bind)),
                ("version", Arg::Text(&version)),
                ("core", Arg::Text(&settings.core_api)),
            ];
            service_log::say(catalog, "run-index", &args);
            Ok(Some(index))
        }
        Err(e) => {
            let (id, reason) = match e {
                StartError::Store(r) => ("run-no-index-store", r),
                StartError::Listen(r) => ("run-no-index-api", r.to_string()),
            };
            let why = vec![
                ("dir", settings.dir),
                ("bind", settings.api_bind),
                ("reason", reason),
            ];
            Err((id, why))
        }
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
        ago: Duration::ZERO,
    };
    for lang in radixd_i18n::Lang::ALL {
        let catalog = Catalog::new(lang).unwrap();
        let text = describe_fault(&fault("Corruption", 1), &catalog);
        assert!(text.contains("index unread"), "{text}");
        assert!(text.contains(": Corruption"), "{text}");
        assert!(text.contains("00-ab-01-00"), "{text}");
        let text = describe_fault(&fault("", 37), &catalog);
        assert!(
            text.contains("37") && !text.contains(": Corruption"),
            "{text}"
        );
    }
}

#[test]
fn the_public_settings_are_the_configuration_s() {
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
}

#[cfg(test)]
#[path = "index_report_tests.rs"]
mod wording_tests;
