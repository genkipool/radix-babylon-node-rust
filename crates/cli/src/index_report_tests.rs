use radixd_api_compat::tls::{Standing, TlsError};

use super::*;

/// `text` in every language: it names all of `holds` and shows no id or placeholder.
fn says(holds: &[&str], text: impl Fn(&Catalog) -> String) {
    for lang in radixd_i18n::Lang::ALL {
        let text = text(&Catalog::new(lang).unwrap());
        for part in holds {
            assert!(text.contains(part), "{lang:?}: {part} not in {text}");
        }
        for raw in ["run-", "certificate-", "{$", "{ $"] {
            assert!(!text.contains(raw), "{lang:?}: {raw} in {text}");
        }
    }
}

#[test]
fn an_api_failure_is_told_with_its_cause_its_count_and_its_trace() {
    let mut fault = Fault {
        about: About::Answer,
        what: "the index does not read",
        cause: "Rocks(\"I/O error\")".into(),
        trace_id: "00-abc-01-00".into(),
        count: 7,
        ago: Duration::ZERO,
    };
    let cause = ": Rocks(\"I/O error\") (";
    says(&[fault.what, cause, "00-abc-01-00", "7"], |c| {
        describe_fault(&fault, c)
    });
    fault.cause.clear();
    says(&["the index does not read"], |c| describe_fault(&fault, c));
    let text = describe_fault(&fault, &Catalog::new(radixd_i18n::Lang::En).unwrap());
    assert!(text.contains("read\" ("), "no cause, no colon: {text}");
}

/// The client of a transaction the node does not take is told nothing: the line is not about an
/// answer, nor has it a trace.
#[test]
fn what_is_no_answer_of_the_api_is_told_without_a_status_or_a_trace() {
    let mut fault = Fault {
        about: About::Submission,
        what: "the node did not take the transaction",
        cause: "\"refused\"".into(),
        trace_id: String::new(),
        count: 1,
        ago: Duration::ZERO,
    };
    let connection = [(About::Connection, 1), (About::Connection, 12)];
    let submission = [(About::Submission, 1), (About::Submission, 12)];
    for (about, count) in submission.into_iter().chain(connection) {
        (fault.about, fault.count) = (about, count);
        says(&[": \"refused\""], |c| {
            let text = describe_fault(&fault, c);
            assert!(
                !text.contains("500") && !text.contains("trace_id"),
                "{text}"
            );
            assert_eq!(text.contains("12"), count == 12, "{text}");
            text
        });
    }
}

#[test]
fn every_connection_being_taken_is_told_with_how_many_came() {
    let mut fault = Fault {
        about: About::Full,
        what: "full",
        cause: String::new(),
        trace_id: String::new(),
        count: 1,
        ago: Duration::ZERO,
    };
    says(&[], |c| describe_fault(&fault, c));
    fault.count = 12;
    says(&["12"], |c| describe_fault(&fault, c));
}

/// One held back by the limit of a line a minute is told with its age: it may be over by then.
#[test]
fn a_failure_told_late_says_how_long_ago_it_was() {
    let mut fault = Fault {
        about: About::Submission,
        what: "the node did not take the transaction",
        cause: "\"refused\"".into(),
        trace_id: String::new(),
        count: 1,
        ago: Duration::from_secs(31),
    };
    for count in [1, 12] {
        fault.count = count;
        says(&["31 s"], |c| describe_fault(&fault, c));
    }
    fault.ago = LATE - Duration::from_millis(1);
    let text = describe_fault(&fault, &Catalog::new(radixd_i18n::Lang::En).unwrap());
    assert!(!text.contains(" ago"), "{text}");
}

/// What happened comes first, then the API's failures, which are errors.
#[test]
fn news_and_failures_are_told_with_their_severity() {
    let fault = Fault {
        about: About::Answer,
        what: "the index does not read",
        cause: String::new(),
        trace_id: "00-abc-01-00".into(),
        count: 1,
        ago: Duration::ZERO,
    };
    let catalog = Catalog::new(radixd_i18n::Lang::En).unwrap();
    let told = lines(vec![Event::InStep { version: 77 }], &[fault], &catalog);
    let [(info, step), (error, failure)] = &told[..] else {
        panic!("{told:?}")
    };
    assert_eq!((*info, *error), (Level::Info, Level::Error));
    assert!(step.contains("77"), "{step}");
    assert!(failure.contains("00-abc-01-00"), "{failure}");
}

#[test]
fn the_certificate_s_news_name_their_cause_and_their_severity() {
    let of = |event: &dyn Fn() -> Event, level: Level, holds: &[&str]| {
        assert_eq!(event().level(), level, "{holds:?}");
        says(holds, |c| describe(event(), c));
    };
    of(&|| Event::NewCertificate, Level::Info, &[]);
    of(&|| Event::CertificateRestored, Level::Info, &[]);
    let read = |kept| Event::CertificateError {
        error: TlsError::Read {
            path: "/tls/c.pem".into(),
            reason: "denied".into(),
        },
        kept,
    };
    of(&|| read(true), Level::Warning, &["/tls/c.pem", "denied"]);
    of(&|| read(false), Level::Error, &["/tls/c.pem", "denied"]);
    let en = Catalog::new(radixd_i18n::Lang::En).unwrap();
    assert_ne!(describe(read(true), &en), describe(read(false), &en));
    for (standing, level, days) in [
        (Standing::Good(58), Level::Info, "58"),
        (Standing::Ending(4), Level::Warning, "4"),
        (Standing::Over, Level::Error, ""),
        (Standing::Early, Level::Error, ""),
    ] {
        of(&|| Event::CertificateDates(standing), level, &[days]);
    }
}

#[test]
fn a_certificate_that_cannot_be_used_is_told_with_its_file_or_its_reason() {
    let path = || std::path::PathBuf::from("/tls/x.pem");
    for (error, holds) in [
        (TlsError::NoCertificate(path()), "/tls/x.pem"),
        (TlsError::NoKey(path()), "/tls/x.pem"),
        (TlsError::Unusable("not a pair".into()), "not a pair"),
    ] {
        says(&[holds], |c| describe_tls(&error, c));
    }
}

#[test]
fn the_public_address_is_told_with_its_scheme_its_limits_or_why_it_is_closed() {
    let told = |event: &dyn Fn() -> Event, level, holds: &[&str]| {
        assert_eq!(event().level(), level, "{holds:?}");
        says(holds, |c| describe(event(), c));
    };
    let open = |https, ms: Option<u64>| Event::PublicOpen {
        address: SocketAddr::from(([192, 0, 2, 1], 5209)),
        https,
        work: ms.map(Duration::from_millis),
    };
    let plain = ["http://192.0.2.1:5209", "321"];
    told(&|| open(false, Some(321)), Level::Info, &plain);
    told(
        &|| open(true, Some(321)),
        Level::Info,
        &["https://192.0.2.1:5209"],
    );
    let free = ["http://192.0.2.1:5209", "limits = false"];
    told(&|| open(false, None), Level::Warning, &free);
    let taken = || Event::NoPublic {
        bind: "[::]:5209".into(),
        reason: "address in use".into(),
        again: Duration::from_secs(90),
    };
    told(
        &taken,
        Level::Error,
        &["[::]:5209", "address in use", "2 min"],
    );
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
                reason: seed::Reason::Said("locked".into()),
                again: Duration::from_secs(121),
            },
            &["/db/y", "locked", "3 min"],
        );
        // Killed by the system: said as the node's own end is.
        told(
            Event::SeedError {
                node_db: "/db/y".into(),
                reason: seed::Reason::Ended(std::os::unix::process::ExitStatusExt::from_raw(9)),
                again: Duration::from_secs(60),
            },
            &["9", "journalctl -k", "1 min"],
        );
        told(
            Event::Waiting {
                node_db: "/db/z".into(),
            },
            &["/db/z"],
        );
        told(
            Event::CatchingUp {
                version: 1_234_567,
                rate: 2_045,
            },
            &["1234567", "2045"],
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
        let node = "http://127.0.0.1:3333".to_owned();
        told(
            Event::NotFed { node },
            &["127.0.0.1:3333", "java.dist_dir", "enabled = false"],
        );
        told(Event::NoNodeDb, &["db.location"]);
        told(Event::ClearedLeftovers, &[]);
        told(Event::ClearedOtherFormat, &[]);
        let (version, dir) = (575_632_399, "/index/here".to_owned());
        told(
            Event::Refilling { version, dir },
            &["575632399", "/index/here"],
        );
        let again = Duration::from_secs(3600);
        let reason = "busy".to_owned();
        told(Event::ClearError { reason, again }, &["busy", "60 min"]);
        let reason = "gone".to_owned();
        told(Event::ReopenError { reason, again }, &["gone", "60 min"]);
        told(Event::ApiStopped("no threads".into()), &["no threads"]);
    }
}
