//! The arguments of `export run` and `export verify`. Every word must be a known `--flag=value`,
//! given once, in UTF-8; numbers must parse. Anything else is refused, so a typo such as
//! `--max-segment=1` never runs a different export than the one asked for.

use std::collections::BTreeMap;
use std::ffi::OsString;

/// `export run --core-api=URL --network=NAME --out=DIR [--max-segments=N] [--retries=N]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportRun {
    /// Core API base URL of the node to read from.
    pub core_api: String,
    /// Network the node must be on.
    pub network: String,
    /// Folder of the copy.
    pub out: String,
    /// Segments to write before stopping; no limit when absent.
    pub max_segments: u64,
    /// Retries of a failed page.
    pub retries: u32,
}

/// `export verify --out=DIR [--core-api=URL --network=NAME [--allow-pruning=FILE]] [--sample=N]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportVerify {
    /// Folder of the copy.
    pub out: String,
    /// The node to check the copy against, `(core API URL, network)`, when both are given.
    pub node: Option<(String, String)>,
    /// The pruning permission file to write, which needs the node.
    pub allow_pruning: Option<String>,
    /// Rows to compare.
    pub sample: u32,
}

/// The catalog id of the sentence that refuses the arguments.
pub type ArgsRefusal = &'static str;

const USAGE: ArgsRefusal = "export-usage";

/// The `export run` arguments, or why they are refused.
///
/// # Errors
/// The catalog id of the refusal: an unknown, repeated, non-UTF-8 or malformed word, a missing
/// required flag or a number that does not parse.
pub fn export_run_args(words: &[OsString]) -> Result<ExportRun, ArgsRefusal> {
    let mut f = flags(
        words,
        &["core-api", "network", "out", "max-segments", "retries"],
    )?;
    Ok(ExportRun {
        core_api: f.remove("core-api").ok_or(USAGE)?,
        network: f.remove("network").ok_or(USAGE)?,
        out: f.remove("out").ok_or(USAGE)?,
        max_segments: number(f.remove("max-segments"), u64::MAX)?,
        retries: number(f.remove("retries"), 5)?,
    })
}

/// The `export verify` arguments, or why they are refused.
///
/// # Errors
/// As [`export_run_args`], and `export-allow-needs-node` when `--allow-pruning` comes without
/// both `--core-api` and `--network`: permission to prune needs the copy checked against the
/// node's own rows.
pub fn export_verify_args(words: &[OsString]) -> Result<ExportVerify, ArgsRefusal> {
    let mut f = flags(
        words,
        &["out", "core-api", "network", "allow-pruning", "sample"],
    )?;
    let out = f.remove("out").ok_or(USAGE)?;
    let sample = number(f.remove("sample"), 1000)?;
    let node = f.remove("core-api").zip(f.remove("network"));
    let allow_pruning = f.remove("allow-pruning");
    if allow_pruning.is_some() && node.is_none() {
        return Err("export-allow-needs-node");
    }
    Ok(ExportVerify {
        out,
        node,
        allow_pruning,
        sample,
    })
}

/// `--name=value` words by name; refused unless every word is one of `known`, given once.
fn flags(words: &[OsString], known: &[&str]) -> Result<BTreeMap<String, String>, ArgsRefusal> {
    let mut found = BTreeMap::new();
    for word in words {
        let (name, value) = word
            .to_str()
            .and_then(|w| w.strip_prefix("--"))
            .and_then(|w| w.split_once('='))
            .filter(|(name, _)| known.contains(name))
            .ok_or(USAGE)?;
        if found.insert(name.to_owned(), value.to_owned()).is_some() {
            return Err(USAGE);
        }
    }
    Ok(found)
}

fn number<T: std::str::FromStr>(value: Option<String>, default: T) -> Result<T, ArgsRefusal> {
    value.map_or(Ok(default), |v| v.parse().map_err(|_| USAGE))
}

#[cfg(test)]
#[path = "export_args_tests.rs"]
mod tests;
