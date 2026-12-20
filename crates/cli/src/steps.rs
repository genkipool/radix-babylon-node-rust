//! Steps on the host that a command runs one after another, stopping at the first that fails and
//! naming it: `init`, its shared-ledger and credential parts, and `service`.

use crate::host::Host;

/// A refusal or a failed step: its message id and the one argument it names.
pub(crate) type Stop = (&'static str, &'static str, String);

/// Runs `program args`, or names it as the step that failed.
pub(crate) fn run_step(host: &dyn Host, program: &str, args: &[&str]) -> Result<(), Stop> {
    host.command(program, args)
        .map(|_| ())
        .ok_or_else(|| step_failed(program, args))
}

/// The stop that names `program args` as the step that failed.
pub(crate) fn step_failed(program: &str, args: &[&str]) -> Stop {
    let shown = std::iter::once(program)
        .chain(args.iter().copied())
        .collect::<Vec<_>>()
        .join(" ");
    ("step-failed", "command", shown)
}

/// The sha256 of a file, as `sha256sum` prints it; `None` when it could not be read.
pub(crate) fn sha256(host: &dyn Host, path: &str) -> Option<String> {
    sha256_step(host, path).ok().flatten()
}

/// The sha256 of a file as a step: the step fails when `sha256sum` does, and gives `None` when
/// it printed nothing (no sum, so no match).
pub(crate) fn sha256_step(host: &dyn Host, path: &str) -> Result<Option<String>, Stop> {
    let out = host
        .command("sha256sum", &[path])
        .ok_or_else(|| step_failed("sha256sum", &[path]))?;
    Ok(out.split_whitespace().next().map(str::to_owned))
}
