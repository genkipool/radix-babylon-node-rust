use radixd_api_compat::tls::{Standing, TlsError};

use super::*;

const FILE: &str = "schema_version = 1\nnetwork = \"mainnet\"\nnode_type = \"full\"\npublic_http = true\n[public]\nbind = \"127.0.0.1:5209\"\n";

fn config(more: &str) -> radixd_config::Config {
    let text = format!("{FILE}{more}");
    radixd_config::check(&text, Vec::new()).unwrap().config
}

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
    };
    let whole = "the index does not read: Rocks(\"I/O error\")";
    says(&[whole, "00-abc-01-00", "7"], |c| describe_fault(&fault, c));
    fault.cause.clear();
    says(&["the index does not read"], |c| describe_fault(&fault, c));
    let text = describe_fault(&fault, &Catalog::new(radixd_i18n::Lang::En).unwrap());
    assert!(!text.contains("read:"), "no cause, no colon: {text}");
}

/// The client of a transaction the node does not take is told nothing: the line is not about an
/// answer, nor has it a trace.
#[test]
fn a_transaction_the_node_does_not_take_is_told_as_such() {
    let mut fault = Fault {
        about: About::Submission,
        what: "the node did not take the transaction",
        cause: "\"refused\"".into(),
        trace_id: String::new(),
        count: 1,
    };
    for count in [1, 12] {
        fault.count = count;
        says(&["not take the transaction: \"refused\""], |c| {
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

/// What happened comes first, then the API's failures, which are errors.
#[test]
fn news_and_failures_are_told_with_their_severity() {
    let fault = Fault {
        about: About::Answer,
        what: "the index does not read",
        cause: String::new(),
        trace_id: "00-abc-01-00".into(),
        count: 1,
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
    let open = || Ok(SocketAddr::from(([127, 0, 0, 1], 5209)));
    let told = |public: &std::io::Result<SocketAddr>, more, level, holds: &[&str]| {
        let config = config(more);
        assert_eq!(public_level(public, &config), level, "{more}");
        says(holds, |c| describe_public(public, &config, c));
    };
    told(&open(), "", Level::Info, &["http://127.0.0.1:5209"]);
    let tls = "certificate = \"/c.pem\"\nprivate_key = \"/k.pem\"\n";
    told(&open(), tls, Level::Info, &["https://127.0.0.1:5209"]);
    let free = "limits = false\n";
    told(
        &open(),
        free,
        Level::Warning,
        &["127.0.0.1:5209", "limits = false"],
    );
    let taken = Err(std::io::Error::other("address in use"));
    told(
        &taken,
        "",
        Level::Error,
        &["127.0.0.1:5209", "address in use"],
    );
}
