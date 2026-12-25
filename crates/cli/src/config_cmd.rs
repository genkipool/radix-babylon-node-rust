//! `config check|get|set` and the configuration refusals every command shares.

use std::ffi::OsString;
use std::fmt::Write as _;

use radixd_config::{ConfigError, Origin};
use radixd_i18n::{Arg, Catalog};

use crate::{Host, Outcome, ReadError, count, exit, line, prefixed_env};

pub(crate) fn config_get(
    key: &str,
    path: &str,
    vars: Vec<(OsString, OsString)>,
    catalog: &Catalog,
    host: &dyn Host,
) -> Outcome {
    let checked = match load_config(path, vars, catalog, &|p| host.read(p)) {
        Ok(c) => c,
        Err(refused) => return refused,
    };
    match radixd_config::effective(&checked.config).get(key) {
        Some(value) => {
            let origin = origin_word(checked.origins.get(key), catalog);
            Outcome::out(exit::OK, format!("{value}  ({origin})\n"))
        }
        None => Outcome::err(
            exit::USAGE,
            line(catalog.text(
                "config-error-unknown-key",
                &[("path", Arg::Text(path)), ("key", Arg::Text(key))],
            )),
        ),
    }
}

pub(crate) fn config_set(
    key: &str,
    value: &str,
    path: &str,
    vars: Vec<(OsString, OsString)>,
    catalog: &Catalog,
    host: &dyn Host,
) -> Outcome {
    let env = match prefixed_env(vars) {
        Ok(env) => env,
        Err(bad) => {
            return Outcome::err(
                exit::CRITICAL,
                line(catalog.text("env-not-text", &[("name", Arg::Text(&bad))])),
            );
        }
    };
    let text = match host.read(path) {
        Ok(t) => t,
        Err(e) => {
            return Outcome::err(
                exit::CRITICAL,
                line(catalog.text(e.message_id(), &[("path", Arg::Text(path))])),
            );
        }
    };
    let pairs: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let edited = match radixd_config::set_key(&text, key, value, &pairs) {
        Ok(e) => e,
        Err(err) => return Outcome::err(exit::CRITICAL, line(refusal(path, &err, catalog))),
    };
    if let Err(e) = host.replace(path, &text, &edited.text) {
        return Outcome::err(
            exit::CRITICAL,
            line(catalog.text(e.message_id(), &[("path", Arg::Text(path))])),
        );
    }
    let mut out = line(catalog.text(
        "config-set-done",
        &[("path", Arg::Text(path)), ("key", Arg::Text(key))],
    ));
    if let Some(var) = &edited.hidden_by {
        out.push_str(&line(catalog.text(
            "config-set-hidden",
            &[("key", Arg::Text(key)), ("name", Arg::Text(var))],
        )));
    }
    out.push_str(&line(catalog.text("config-set-reload", &[])));
    for w in &edited.checked.warnings {
        let id = format!("warning-{}", w.code());
        let _ = writeln!(out, "  - {}", catalog.text(&id, &[]));
    }
    let code = if edited.hidden_by.is_some() || !edited.checked.warnings.is_empty() {
        exit::WARNING
    } else {
        exit::OK
    };
    Outcome::out(code, out)
}

/// Reads `path` and checks it with the `RADIXD_…` variables of `vars`: what every command that
/// uses the configuration starts with. A refusal comes back as the [`Outcome`] to print.
///
/// # Errors
/// The outcome to print when the file cannot be read, a variable is not text or the
/// configuration is refused.
pub fn load_config(
    path: &str,
    vars: Vec<(OsString, OsString)>,
    catalog: &Catalog,
    read_file: &dyn Fn(&str) -> Result<String, ReadError>,
) -> Result<radixd_config::Checked, Outcome> {
    let env = prefixed_env(vars).map_err(|bad| {
        Outcome::err(
            exit::CRITICAL,
            line(catalog.text("env-not-text", &[("name", Arg::Text(&bad))])),
        )
    })?;
    let text = read_file(path).map_err(|e| {
        Outcome::err(
            exit::CRITICAL,
            line(catalog.text(e.message_id(), &[("path", Arg::Text(path))])),
        )
    })?;
    let pairs = env.iter().map(|(k, v)| (k.as_str(), v.as_str()));
    radixd_config::check(&text, pairs)
        .map_err(|err| Outcome::err(exit::CRITICAL, line(refusal(path, &err, catalog))))
}

/// The catalog's sentence for a refused configuration, with its data filled in.
fn refusal(path: &str, err: &ConfigError, catalog: &Catalog) -> String {
    let p = ("path", Arg::Text(path));
    match err {
        ConfigError::Syntax { line, column } => catalog.text(
            "config-error-syntax",
            &[
                p,
                ("line", Arg::Count(count(*line))),
                ("column", Arg::Count(count(*column))),
            ],
        ),
        ConfigError::UnknownKey { key } => {
            catalog.text("config-error-unknown-key", &[p, ("key", Arg::Text(key))])
        }
        ConfigError::MissingKey { key } => {
            catalog.text("config-error-missing-key", &[p, ("key", Arg::Text(key))])
        }
        ConfigError::BadValue {
            key: Some(key),
            origin,
        } => {
            let origin = origin_word(origin.as_ref(), catalog);
            catalog.text(
                "config-error-bad-value",
                &[p, ("key", Arg::Text(key)), ("origin", Arg::Text(&origin))],
            )
        }
        ConfigError::BadValue { key: None, .. } => {
            catalog.text("config-error-bad-value-unlocated", &[p])
        }
        ConfigError::UnknownOverride { name } => catalog.text(
            "config-error-unknown-override",
            &[("name", Arg::Text(name))],
        ),
        ConfigError::OverrideHitsValue { name } => catalog.text(
            "config-error-override-hits-value",
            &[("name", Arg::Text(name))],
        ),
        ConfigError::UnsupportedSchema { found } => catalog.text(
            "config-error-schema",
            &[
                p,
                ("found", Arg::Count(u64::from(*found))),
                (
                    "supported",
                    Arg::Count(u64::from(radixd_config::SCHEMA_VERSION)),
                ),
            ],
        ),
    }
}

/// `config check FILE`: the settings in force and every warning; exit code WARNING when any.
pub(crate) fn config_check(
    path: &str,
    vars: Vec<(OsString, OsString)>,
    catalog: &Catalog,
    host: &dyn Host,
) -> Outcome {
    match load_config(path, vars, catalog, &|p| host.read(p)) {
        Ok(checked) => {
            let code = if checked.warnings.is_empty() {
                exit::OK
            } else {
                exit::WARNING
            };
            Outcome::out(code, report(path, &checked, catalog))
        }
        Err(refused) => refused,
    }
}

fn report(path: &str, checked: &radixd_config::Checked, catalog: &Catalog) -> String {
    let mut out = line(catalog.text("config-ok", &[("path", Arg::Text(path))]));
    for (key, value) in radixd_config::effective(&checked.config) {
        let origin = origin_word(checked.origins.get(&key), catalog);
        let _ = writeln!(out, "  {key} = {value}  ({origin})");
    }
    if !checked.warnings.is_empty() {
        let n = count(checked.warnings.len());
        out.push_str(&line(
            catalog.text("config-warnings", &[("count", Arg::Count(n))]),
        ));
        for w in &checked.warnings {
            let id = format!("warning-{}", w.code());
            let _ = writeln!(out, "  - {}", catalog.text(&id, &[]));
        }
    }
    out
}

fn origin_word(origin: Option<&Origin>, catalog: &Catalog) -> String {
    let id = match origin {
        Some(Origin::File) => "config-origin-file",
        Some(Origin::Env) => "config-origin-env",
        None => "config-origin-default",
    };
    catalog.text(id, &[])
}

#[cfg(test)]
#[path = "config_cmd_tests.rs"]
mod tests;
