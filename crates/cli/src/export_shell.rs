//! `export run`: the prototype Parquet export, carried out against a node's N10a stream.

use std::path::Path;
use std::time::Duration;

use radix_babylon_node_rust::{Outcome, exit};
use radixd_history_export::{
    LedgerPages, Manifest, Page, PageError, SegmentOutcome, export_segment,
};
use radixd_i18n::{Arg, Catalog};

const PAGE_LIMIT: u32 = 1000;
/// Genesis transactions are large: a page may carry hundreds of megabytes of hex.
const MAX_PAGE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

struct HttpPages {
    retries: u32,
    agent: ureq::Agent,
    url: String,
    network: String,
}

impl LedgerPages for HttpPages {
    fn page(&self, from: u64, limit: u32) -> Result<Page, PageError> {
        let body = format!(
            r#"{{"network":"{}","from_state_version":{from},"limit":{limit}}}"#,
            self.network
        );
        let mut wait = Duration::from_secs(1);
        let mut last = String::new();
        for _ in 0..self.retries.max(1) {
            match self
                .agent
                .post(&self.url)
                .header("Content-Type", "application/json")
                .send(&body)
            {
                Ok(mut response) => {
                    let text = response
                        .body_mut()
                        .with_config()
                        .limit(MAX_PAGE_BYTES)
                        .read_to_string();
                    return text
                        .map_err(|e| PageError::Http(e.to_string()))
                        .and_then(|t| Page::parse(&t));
                }
                Err(e) => last = e.to_string(),
            }
            std::thread::sleep(wait);
            wait = (wait * 2).min(Duration::from_secs(30));
        }
        Err(PageError::Http(last))
    }
}

pub(crate) fn http_pages(core_api: &str, network: &str, retries: u32) -> impl LedgerPages + use<> {
    HttpPages {
        retries,
        agent: ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(120)))
            .build()
            .into(),
        url: format!(
            "{}/core/stream/ledger-transactions",
            core_api.trim_end_matches('/')
        ),
        network: network.to_owned(),
    }
}

pub(crate) struct ExportArgs<'a> {
    pub core_api: &'a str,
    pub network: &'a str,
    pub out: &'a str,
    pub max_segments: u64,
    pub retries: u32,
}

pub(crate) fn run(args: &ExportArgs<'_>, catalog: &Catalog) -> Outcome {
    let dir = Path::new(args.out);
    let manifest_path = dir.join("manifest.json");
    let mut manifest = match std::fs::read_to_string(&manifest_path) {
        Ok(text) => match Manifest::parse(&text) {
            Ok(m) if m.network == args.network => m,
            _ => return fail(catalog, "export-bad-manifest", args.out),
        },
        Err(_) => Manifest::new(args.network),
    };
    if std::fs::create_dir_all(dir).is_err() {
        return fail(catalog, "export-cannot-write", args.out);
    }
    let pages = HttpPages {
        retries: args.retries,
        agent: ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(120)))
            .build()
            .into(),
        url: format!(
            "{}/core/stream/ledger-transactions",
            args.core_api.trim_end_matches('/')
        ),
        network: args.network.to_owned(),
    };
    let mut written = 0;
    while written < args.max_segments {
        let index = manifest.next_index();
        let started = std::time::Instant::now();
        match export_segment(&pages, dir, args.network, index, PAGE_LIMIT) {
            Ok(SegmentOutcome::Written(entry)) => {
                let line = catalog.text(
                    "export-segment",
                    &[
                        ("index", Arg::Count(entry.index)),
                        ("rows", Arg::Count(entry.rows)),
                        ("mb", Arg::Count(entry.bytes / 1_000_000)),
                        ("seconds", Arg::Count(started.elapsed().as_secs())),
                    ],
                );
                eprintln!("{line}");
                if manifest.push(entry).is_err()
                    || write_manifest(&manifest_path, &manifest).is_err()
                {
                    return fail(catalog, "export-cannot-write", args.out);
                }
                written += 1;
            }
            Ok(SegmentOutcome::NotYetComplete) => break,
            Err(e) => {
                eprintln!("{e:?}");
                return fail(catalog, "export-failed", args.out);
            }
        }
    }
    Outcome {
        code: exit::OK,
        stdout: format!(
            "{}\n",
            catalog.text(
                "export-done",
                &[("segments", Arg::Count(manifest.next_index()))]
            )
        ),
        stderr: String::new(),
    }
}

fn write_manifest(path: &Path, manifest: &Manifest) -> std::io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, manifest.to_json())?;
    std::fs::File::open(&tmp)?.sync_all()?;
    std::fs::rename(&tmp, path)
}

fn fail(catalog: &Catalog, id: &str, dir: &str) -> Outcome {
    Outcome {
        code: exit::CRITICAL,
        stdout: String::new(),
        stderr: format!("{}\n", catalog.text(id, &[("dir", Arg::Text(dir))])),
    }
}

/// Where and for which network `export verify` may give the node permission to prune.
pub(crate) struct Allow<'a> {
    /// The node's permission file (`RADIXDLT_HISTORY_PRUNING_ALLOWED_FILE`).
    pub(crate) file: &'a str,
    /// The network the node was asked about (`--network`).
    pub(crate) network: &'a str,
}

/// `export verify`: every file against the manifest, and sampled rows against the node. With
/// `allow`, and only when nothing was found, writes the node's pruning permission: one past the
/// end of the gapless copy from version 1 (F4-10: never prune what is not safely copied).
pub(crate) fn verify_export(
    out: &str,
    node: Option<&dyn LedgerPages>,
    sample: u32,
    allow: Option<&Allow<'_>>,
    catalog: &Catalog,
) -> Outcome {
    let dir = Path::new(out);
    let Ok(manifest) = std::fs::read_to_string(dir.join("manifest.json"))
        .map_err(|_| ())
        .and_then(|t| Manifest::parse(&t).map_err(|_| ()))
    else {
        return fail(catalog, "export-bad-manifest", out);
    };
    if let Some(a) = allow
        && a.network != manifest.network
    {
        return refuse_allow(
            catalog,
            "export-allow-network",
            &[("network", a.network), ("manifest", &manifest.network)],
        );
    }
    let findings = radixd_history_export::verify(dir, &manifest, node, sample);
    for f in &findings {
        eprintln!("{f:?}");
    }
    let id = if findings.is_empty() {
        "export-verify-ok"
    } else {
        "export-verify-failed"
    };
    let text = catalog.text(
        id,
        &[
            ("segments", Arg::Count(manifest.segments.len() as u64)),
            ("findings", Arg::Count(findings.len() as u64)),
        ],
    );
    let mut stdout = format!("{text}\n");
    if let (Some(a), true) = (allow, findings.is_empty()) {
        let Some(below) = manifest.prunable_below() else {
            return refuse_allow(catalog, "export-allow-no-start", &[]);
        };
        let below_text = below.to_string();
        if write_atomically(Path::new(a.file), &format!("{below}\n")).is_err() {
            return refuse_allow(catalog, "write-other", &[("path", a.file)]);
        }
        stdout.push_str(&catalog.text(
            "export-allow-written",
            &[
                ("version", Arg::Text(&below_text)),
                ("path", Arg::Text(a.file)),
            ],
        ));
        stdout.push('\n');
    }
    Outcome {
        code: if findings.is_empty() {
            exit::OK
        } else {
            exit::CRITICAL
        },
        stdout,
        stderr: String::new(),
    }
}

fn refuse_allow(catalog: &Catalog, id: &str, args: &[(&str, &str)]) -> Outcome {
    let args: Vec<(&str, Arg<'_>)> = args.iter().map(|(k, v)| (*k, Arg::Text(v))).collect();
    Outcome {
        code: exit::CRITICAL,
        stdout: String::new(),
        stderr: format!("{}\n", catalog.text(id, &args)),
    }
}

/// Through a temporary file and a rename: the node never reads half a number.
fn write_atomically(path: &Path, text: &str) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}
