//! Text a person reads, from per-language Fluent catalogs (`locales/<lang>/radixd.ftl`).
//!
//! Adding a language is adding a catalog: no code holds a sentence. The catalogs are compiled in,
//! so a missing file can never leave an operator without messages.

use std::fmt;

use fluent_bundle::{FluentArgs, FluentBundle, FluentResource, FluentValue};
use unic_langid::LanguageIdentifier;

/// The languages with a catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    /// English, the fallback.
    En,
    /// Spanish.
    Es,
}

impl Lang {
    /// Every language, for tests and `--help`.
    pub const ALL: [Self; 2] = [Self::En, Self::Es];

    /// The language a locale value names (`LC_ALL`, `LC_MESSAGES` or `LANG`, e.g. `es_ES.UTF-8`);
    /// English for anything without a catalog.
    #[must_use]
    pub fn from_locale(value: Option<&str>) -> Self {
        match value.map(|v| v.get(..2).unwrap_or(v).to_ascii_lowercase()) {
            Some(code) if code == "es" => Self::Es,
            _ => Self::En,
        }
    }

    const fn tag(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Es => "es",
        }
    }

    const fn source(self) -> &'static str {
        match self {
            Self::En => include_str!("../locales/en/radixd.ftl"),
            Self::Es => include_str!("../locales/es/radixd.ftl"),
        }
    }
}

/// A catalog that could not be loaded: a build defect, caught by the tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogError(String);

impl fmt::Display for CatalogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "message catalog: {}", self.0)
    }
}

impl std::error::Error for CatalogError {}

/// One language's messages.
pub struct Catalog {
    bundle: FluentBundle<FluentResource>,
}

impl fmt::Debug for Catalog {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Catalog").finish_non_exhaustive()
    }
}

impl Catalog {
    /// Loads `lang`'s catalog.
    ///
    /// # Errors
    /// [`CatalogError`] when the compiled-in catalog does not parse or its language tag is wrong.
    pub fn new(lang: Lang) -> Result<Self, CatalogError> {
        Self::from_source(lang.tag(), lang.source())
    }

    fn from_source(tag: &str, source: &str) -> Result<Self, CatalogError> {
        let id: LanguageIdentifier = tag.parse().map_err(|e| CatalogError(format!("{e:?}")))?;
        let resource = FluentResource::try_new(source.to_owned())
            .map_err(|(_, errors)| CatalogError(format!("{} parse errors", errors.len())))?;
        let mut bundle = FluentBundle::new(vec![id]);
        // Terminals show the Unicode isolation marks as stray characters.
        bundle.set_use_isolating(false);
        bundle
            .add_resource(resource)
            .map_err(|errors| CatalogError(format!("{} duplicate messages", errors.len())))?;
        Ok(Self { bundle })
    }

    /// Whether the catalog has a message `id`.
    #[must_use]
    pub fn has(&self, id: &str) -> bool {
        self.bundle.has_message(id)
    }

    /// The message `id` with its arguments filled in. A message missing from the catalog comes
    /// back as its id, so the reader still sees which one it was; the tests keep that from
    /// shipping.
    #[must_use]
    pub fn text(&self, id: &str, args: &[(&str, Arg<'_>)]) -> String {
        let Some(pattern) = self.bundle.get_message(id).and_then(|m| m.value()) else {
            return id.to_owned();
        };
        let mut fluent_args = FluentArgs::new();
        for (name, value) in args {
            let value = match value {
                Arg::Text(s) => FluentValue::from(*s),
                Arg::Count(n) => FluentValue::from(*n),
            };
            fluent_args.set(*name, value);
        }
        let mut errors = Vec::new();
        self.bundle
            .format_pattern(pattern, Some(&fluent_args), &mut errors)
            .into_owned()
    }

    /// Every message id in the catalog.
    #[must_use]
    pub fn ids(lang: Lang) -> Vec<String> {
        ids_in(lang.source())
    }
}

fn ids_in(source: &str) -> Vec<String> {
    FluentResource::try_new(source.to_owned())
        .map(|r| {
            r.entries()
                .filter_map(|e| match e {
                    fluent_syntax::ast::Entry::Message(m) => Some(m.id.name.to_owned()),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A value for a placeholder.
#[derive(Debug, Clone, Copy)]
pub enum Arg<'a> {
    /// Text, shown as is.
    Text(&'a str),
    /// A number, which also picks the plural form.
    Count(u64),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_catalog_loads_and_has_the_same_messages() {
        let mut en = Catalog::ids(Lang::En);
        en.sort();
        assert!(!en.is_empty());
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
}
