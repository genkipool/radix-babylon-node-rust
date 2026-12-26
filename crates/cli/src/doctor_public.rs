//! `doctor`'s check on the certificate of the public address, and the sentences about it that
//! `radixd run` says too.

use radixd_api_compat::tls::{Certificate, Standing, TlsError};
use radixd_config::Config;
use radixd_i18n::{Arg, Catalog};

use crate::doctor_cmd::{Finding, Level, finding};
use crate::host::Host;

/// The check on the certificate; none when the API is not open to others, or not with one.
pub(crate) fn certificate_findings(
    config: &Config,
    catalog: &Catalog,
    host: &dyn Host,
) -> Vec<Finding> {
    let files = config.public_certificate();
    let Some((chain, key)) = files.filter(|_| config.public_http && config.index_enabled()) else {
        return Vec::new();
    };
    let mut unread = Vec::new();
    let mut read = |path: &str| {
        let text = host.read(path);
        text.map_err(|e| unread.push(finding(Level::Critical, e.message_id(), &[("path", path)])))
            .unwrap_or_default()
    };
    let (chain_pem, key_pem) = (read(chain), read(key));
    if !unread.is_empty() {
        return unread;
    }
    let certificate = Certificate::new(chain.into(), key.into());
    let (level, id, args) = match certificate.check(chain_pem.as_bytes(), key_pem.as_bytes()) {
        Ok(dates) => {
            let standing = dates.at(i64::try_from(host.now_unix()).unwrap_or(i64::MAX));
            let level = match standing {
                Standing::Good(_) => Level::Ok,
                Standing::Ending(_) => Level::Warning,
                Standing::Early | Standing::Over => Level::Critical,
            };
            let (id, days) = describe_dates(standing);
            (level, id, ("days", days.to_string()))
        }
        Err(error) => {
            let reason = describe_tls(&error, catalog);
            (Level::Critical, "doctor-certificate", ("reason", reason))
        }
    };
    vec![finding(level, id, &[(args.0, &args.1)])]
}

/// The sentence about a certificate's dates, and the `days` it takes.
#[must_use]
pub const fn describe_dates(standing: Standing) -> (&'static str, i64) {
    match standing {
        Standing::Early => ("certificate-early", 0),
        Standing::Good(days) => ("certificate-good", days),
        Standing::Ending(days) => ("certificate-ending", days),
        Standing::Over => ("certificate-over", 0),
    }
}

/// Why a certificate cannot be used.
#[must_use]
pub fn describe_tls(error: &TlsError, catalog: &Catalog) -> String {
    let (id, path, reason) = match error {
        TlsError::Read { path, reason } => ("run-tls-read", Some(path), reason.as_str()),
        TlsError::NoCertificate(path) => ("run-tls-no-certificate", Some(path), ""),
        TlsError::NoKey(path) => ("run-tls-no-key", Some(path), ""),
        TlsError::Unusable(reason) => ("run-tls-unusable", None, reason.as_str()),
    };
    let path = path.map_or_else(String::new, |p| p.display().to_string());
    let args = [("path", Arg::Text(&path)), ("reason", Arg::Text(reason))];
    catalog.text(id, &args)
}

#[cfg(test)]
#[path = "doctor_public_tests.rs"]
mod tests;
