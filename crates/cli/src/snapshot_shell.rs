//! The shell pipelines `ledger snapshot` runs: tar and a compressor joined by a pipe, which a
//! single command cannot express. Paths and program names reach them only as positional
//! arguments (`bash -c SCRIPT bash ARG…`), never inside the script text.

use crate::host::Host;
use crate::node_user::as_user;

/// `$1` ledger directory, `$2` archive to write. Prints the archive's sha256, then its size.
pub(crate) const PACK: &str = r#"set -euo pipefail
cd "$1"
tar --sort=name -cf - state_manager | zstd -q -T0 -3 | tee "$2" | sha256sum | cut -d' ' -f1
stat -c %s "$2""#;

/// `$1` archive, `$2` decompressor. Prints the archive's entries.
pub(crate) const LIST: &str = r#"set -euo pipefail
"$2" -dc "$1" | tar -tf -"#;

/// `$1` archive, `$2` decompressor, `$3` ledger directory: unpacks there, owned by whoever runs
/// it (after root, the caller hands the folder to the node's user).
pub(crate) const UNPACK: &str = r#"set -euo pipefail
"$2" -dc "$1" | tar -xf - --no-same-owner -C "$3""#;

fn bash(host: &dyn Host, script: &str, args: &[&str]) -> Option<String> {
    let mut all = vec!["-c", script, "bash"];
    all.extend_from_slice(args);
    host.command("bash", &all)
}

/// Packs `ledger/state_manager` into `archive`: its sha256 and size.
pub(crate) fn pack(host: &dyn Host, ledger: &str, archive: &str) -> Option<(String, u64)> {
    let out = bash(host, PACK, &[ledger, archive])?;
    let mut lines = out.lines().map(str::trim);
    let sha = lines.next()?.to_owned();
    let bytes = lines.next()?.parse().ok()?;
    Some((sha, bytes))
}

/// The entries of `archive`, decompressed with `program`.
pub(crate) fn list(host: &dyn Host, archive: &str, program: &str) -> Option<String> {
    bash(host, LIST, &[archive, program])
}

/// Unpacks `archive`, decompressed with `program`, into `ledger`: as `user`, or as whoever runs
/// radix-cli when there is none.
pub(crate) fn unpack(
    host: &dyn Host,
    user: Option<&str>,
    (archive, program): (&str, &str),
    ledger: &str,
) -> bool {
    let command = ["bash", "-c", UNPACK, "bash", archive, program, ledger];
    match user {
        Some(user) => as_user(user, &command, host).is_some(),
        None => bash(host, UNPACK, &[archive, program, ledger]).is_some(),
    }
}

/// The size of a file, or of a folder with everything in it.
pub(crate) fn bytes(host: &dyn Host, path: &str) -> Option<u64> {
    let out = host.command("du", &["-sb", path])?;
    out.split_whitespace().next()?.parse().ok()
}
