use radixd_config::Config;

use super::*;
use crate::host::ReadError;
use crate::tests::FakeHost;

const FILE: &str = "schema_version = 1\nnetwork = \"mainnet\"\nnode_type = \"full\"\npublic_http = true\n[public]\ncertificate = \"/c.pem\"\nprivate_key = \"/k.pem\"\n";
/// 2027-01-15.
const NOW: u64 = 1_800_000_000;

fn config(text: &str) -> Config {
    radixd_config::check(text, Vec::new()).unwrap().config
}

/// A host with a certificate good until that day of 2027, and its key.
fn host(month: u8, day: u8) -> FakeHost {
    let mut params = rcgen::CertificateParams::new(["node.example".to_owned()]).unwrap();
    params.not_before = rcgen::date_time_ymd(2026, 12, 1);
    params.not_after = rcgen::date_time_ymd(2027, month, day);
    let key = rcgen::KeyPair::generate().unwrap();
    let mut host = FakeHost::new();
    host.now = NOW;
    let pem = params.self_signed(&key).unwrap().pem();
    let mut files = host.files.borrow_mut();
    files.insert("/c.pem".to_owned(), Ok(pem));
    files.insert("/k.pem".to_owned(), Ok(key.serialize_pem()));
    drop(files);
    host
}

fn found(config: &Config, host: &FakeHost) -> Vec<(Level, &'static str, String)> {
    let catalog = Catalog::new(radixd_i18n::Lang::En).unwrap();
    (certificate_findings(config, &catalog, host).into_iter())
        .map(|f| (f.level, f.id, f.args[0].1.as_str().to_owned()))
        .collect()
}

#[test]
fn a_certificate_is_judged_by_its_dates() {
    let config = config(FILE);
    let of = |level, id, days: &str| vec![(level, id, days.to_owned())];
    let good = of(Level::Ok, "certificate-good", "58");
    assert_eq!(found(&config, &host(3, 15)), good);
    let ending = of(Level::Warning, "certificate-ending", "4");
    assert_eq!(found(&config, &host(1, 20)), ending);
    let over = of(Level::Critical, "certificate-over", "0");
    assert_eq!(found(&config, &host(1, 15)), over);
    let mut early = host(3, 15);
    early.now = 1_700_000_000;
    let of_tomorrow = of(Level::Critical, "certificate-early", "0");
    assert_eq!(found(&config, &early), of_tomorrow);
}

#[test]
fn files_that_cannot_be_used_are_critical() {
    let config = config(FILE);
    let host = host(3, 15);
    let other = rcgen::KeyPair::generate().unwrap().serialize_pem();
    let put = |path: &str, text| host.files.borrow_mut().insert(path.to_owned(), text);
    put("/k.pem", Ok(other));
    let unusable = found(&config, &host);
    assert_eq!(
        (unusable[0].0, unusable[0].1),
        (Level::Critical, "doctor-certificate")
    );
    assert!(
        unusable[0].2.contains("do not work together"),
        "{unusable:?}"
    );

    put("/k.pem", Err(ReadError::PermissionDenied));
    put("/c.pem", Err(ReadError::NotFound));
    let unread = [
        ("read-not-found", "/c.pem"),
        ("read-permission-denied", "/k.pem"),
    ]
    .map(|(id, path)| (Level::Critical, id, path.to_owned()));
    assert_eq!(found(&config, &host), unread);
}

#[test]
fn nothing_is_checked_when_the_api_is_not_served_with_a_certificate() {
    let nothing_there = FakeHost::new();
    let closed = config(&FILE.replace("public_http = true", "public_http = false"));
    assert_eq!(found(&closed, &nothing_there), []);
    let in_clear = config(FILE.split("[public]").next().unwrap());
    assert_eq!(found(&in_clear, &nothing_there), []);
}
