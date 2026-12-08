use super::*;

#[test]
fn every_catalog_loads_and_has_the_same_messages() {
    let mut en = Catalog::ids(Lang::En);
    en.sort();
    assert_ne!(en.len(), 0);
    for lang in Lang::ALL {
        Catalog::new(lang).unwrap();
        let mut ids = Catalog::ids(lang);
        ids.sort();
        assert_eq!(ids, en, "{lang:?} differs from English");
    }
}

#[test]
fn placeholders_and_plurals_are_filled() {
    let es = Catalog::new(Lang::Es).unwrap();
    assert_eq!(
        es.text("config-ok", &[("path", Arg::Text("radixd.toml"))]),
        "radixd.toml es válido."
    );
    let en = Catalog::new(Lang::En).unwrap();
    assert!(
        en.text("config-warnings", &[("count", Arg::Count(1))])
            .starts_with("One combination")
    );
    assert!(
        en.text("config-warnings", &[("count", Arg::Count(3))])
            .starts_with("3 combinations")
    );
}

#[test]
fn a_missing_message_shows_its_id() {
    let en = Catalog::new(Lang::En).unwrap();
    assert!(!en.has("no-such-message"));
    assert_eq!(en.text("no-such-message", &[]), "no-such-message");
}

#[test]
fn locale_values_pick_the_language() {
    assert_eq!(Lang::from_locale(Some("es_ES.UTF-8")), Lang::Es);
    assert_eq!(Lang::from_locale(Some("ES")), Lang::Es);
    assert_eq!(Lang::from_locale(Some("en_GB.UTF-8")), Lang::En);
    assert_eq!(Lang::from_locale(Some("fr_FR")), Lang::En);
    assert_eq!(Lang::from_locale(Some("e")), Lang::En);
    assert_eq!(Lang::from_locale(None), Lang::En);
}

#[test]
fn a_broken_catalog_is_an_error_not_a_panic() {
    assert!(Catalog::from_source("not a tag!", "a = b\n").is_err());
    assert!(Catalog::from_source("en", "a = \n= broken {").is_err());
    assert!(Catalog::from_source("en", "a = b\na = c\n").is_err());
    assert_eq!(ids_in("-brand = Radix\nhello = Hi { -brand }\n"), ["hello"]);
}

#[test]
fn errors_name_the_catalog() {
    let e = CatalogError("x".into());
    assert_eq!(e.to_string(), "message catalog: x");
    assert!(format!("{:?}", Catalog::new(Lang::En).unwrap()).contains("Catalog"));
}

#[test]
fn decimals_take_the_language_mark() {
    let es = Catalog::new(Lang::Es).unwrap();
    let en = Catalog::new(Lang::En).unwrap();
    let args = [
        ("total", Arg::Decimal("31.3")),
        ("available", Arg::Decimal("8.0")),
        ("swap", Arg::Decimal("0.5")),
    ];
    assert!(es.text("doctor-memory", &args).contains("31,3 GiB"));
    assert!(en.text("doctor-memory", &args).contains("31.3 GiB"));
}
