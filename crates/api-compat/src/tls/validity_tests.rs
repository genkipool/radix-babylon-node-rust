use rcgen::{CertificateParams, KeyPair, date_time_ymd};

use super::*;

const NOW: i64 = 1_800_000_000;

fn der(from: (i32, u8, u8), until: (i32, u8, u8)) -> Vec<u8> {
    let mut params = CertificateParams::new(["node.example".to_owned()]).unwrap();
    params.not_before = date_time_ymd(from.0, from.1, from.2);
    params.not_after = date_time_ymd(until.0, until.1, until.2);
    let key = KeyPair::generate().unwrap();
    params.self_signed(&key).unwrap().der().to_vec()
}

#[test]
fn the_dates_are_those_the_certificate_was_made_with() {
    // As `date -u -d DATE +%s` gives them; from 2050 on they are written another way.
    let short = Validity::of(&der((1999, 12, 31), (2049, 12, 31))).unwrap();
    assert_eq!((short.from, short.until), (946_598_400, 2_524_521_600));
    let long = Validity::of(&der((2026, 2, 28), (2050, 3, 1))).unwrap();
    assert_eq!((long.from, long.until), (1_772_236_800, 2_529_705_600));
}

#[test]
fn a_time_of_day_counts_and_one_that_is_not_a_date_is_refused() {
    let at = |tag: u8, text: &str| {
        let mut der = vec![tag, u8::try_from(text.len()).unwrap()];
        der.extend(text.as_bytes());
        moment(&der).map(|(at, rest)| (at, rest.len()))
    };
    assert_eq!(at(UTC_TIME, "700102030405Z"), Some((97_445, 0)));
    assert_eq!(at(GENERALIZED_TIME, "19700102030405Z"), Some((97_445, 0)));
    // Two digits of a year go from 1950 to 2049.
    assert_eq!(at(UTC_TIME, "500101000000Z"), Some((-631_152_000, 0)));
    assert_eq!(at(UTC_TIME, "490101000000Z"), Some((2_493_072_000, 0)));
    for text in [
        "",
        "Z",
        "700102030405",
        "7001020304Z",
        "70010203040xZ",
        "7001020304050Z",
    ] {
        assert_eq!(at(UTC_TIME, text), None, "{text}");
    }
    assert_eq!(at(INTEGER, "700102030405Z"), None);
}

#[test]
fn a_certificate_cut_anywhere_before_its_dates_end_has_none() {
    let whole = der((2026, 1, 1), (2027, 1, 1));
    for length in 0..whole.len() {
        assert_eq!(Validity::of(&whole[..length]), None, "{length}");
    }
    assert!(Validity::of(&whole).is_some());
    // A length that says more bytes than there can be.
    assert_eq!(Validity::of(&[SEQUENCE, 0xff, 1, 2, 3]), None);
    assert_eq!(
        element(&[&[SEQUENCE, 0x89][..], &[0xff; 9]].concat(), SEQUENCE),
        None
    );
}

#[test]
fn it_is_ending_when_it_should_have_been_renewed() {
    let of = |days: i64| Validity {
        from: NOW,
        until: NOW + days * DAY,
    };
    let left = |days: i64, left: i64| of(days).at(NOW + days * DAY - left);
    assert_eq!(of(90).at(NOW - 1), Standing::Early);
    assert_eq!(of(90).at(NOW), Standing::Good(90));
    // A fifth of its time...
    assert_eq!(left(90, 18 * DAY), Standing::Good(18));
    assert_eq!(left(90, 18 * DAY - 1), Standing::Ending(17));
    assert_eq!(left(5, DAY), Standing::Good(1));
    assert_eq!(left(5, DAY - 1), Standing::Ending(0));
    // ...and three weeks at most.
    assert_eq!(left(365, 21 * DAY), Standing::Good(21));
    assert_eq!(left(365, 21 * DAY - 1), Standing::Ending(20));
    assert_eq!(left(90, 0), Standing::Ending(0));
    assert_eq!(left(90, -1), Standing::Over);
}

/// The first version of X.509 does not say its version.
#[test]
fn a_certificate_that_does_not_say_its_version_has_dates_too() {
    let of = |tag: u8, parts: &[&[u8]]| {
        let inside = parts.concat();
        [&[tag, u8::try_from(inside.len()).unwrap()][..], &inside].concat()
    };
    let (from, until) = (
        of(UTC_TIME, &[b"260228000000Z"]),
        of(UTC_TIME, &[b"260301000000Z"]),
    );
    let empty = of(SEQUENCE, &[]);
    let dates = of(SEQUENCE, &[&from, &until]);
    let signed = of(SEQUENCE, &[&of(INTEGER, &[&[1]]), &empty, &empty, &dates]);
    let dates = Validity::of(&of(SEQUENCE, &[&signed])).unwrap();
    assert_eq!((dates.from, dates.until), (1_772_236_800, 1_772_323_200));
}
