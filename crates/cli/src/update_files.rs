//! The two files that name the node's distribution, which change together: `radixd.toml`
//! (`java.dist_dir`, the Java code) and the environment file (the native library's folder).

use radixd_i18n::{Arg, Catalog};

use crate::host::WriteError;
use crate::{Host, Outcome, exit};

/// Where the two files are.
pub(crate) struct Paths {
    pub(crate) toml: String,
    pub(crate) env: String,
}

/// The text of the two files that name a distribution.
pub(crate) struct Texts<'a> {
    pub(crate) toml: &'a str,
    pub(crate) env: &'a str,
}

/// Writes both files, or neither: when the second cannot be written the first gets back the
/// text it had (`before`), so the Java code and the native library never
/// differ. `old_dist` is what to set by hand if that fails too.
pub(crate) fn write_both(
    paths: &Paths,
    old_dist: &str,
    new: &Texts<'_>,
    before: &Texts<'_>,
    catalog: &Catalog,
    host: &dyn Host,
) -> Result<(), Outcome> {
    let Paths { toml, env } = paths;
    let refused = |e: WriteError, path: &str| {
        let args = [("path", Arg::Text(path))];
        Outcome::refused(exit::CRITICAL, catalog, e.message_id(), &args)
    };
    host.replace(env, before.env, new.env)
        .map_err(|e| refused(e, env))?;
    let Err(e) = host.replace(toml, before.toml, new.toml) else {
        return Ok(());
    };
    if host.replace(env, new.env, before.env).is_ok() {
        return Err(refused(e, toml));
    }
    let args = [
        ("path", Arg::Text(toml)),
        ("env", Arg::Text(env)),
        ("old", Arg::Text(old_dist)),
    ];
    let id = "update-half-written";
    Err(Outcome::refused(exit::CRITICAL, catalog, id, &args))
}
