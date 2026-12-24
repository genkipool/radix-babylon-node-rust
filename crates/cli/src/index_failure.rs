//! Why the index stopped following the node, and how it is told in the operator's language.

use super::*;
use radixd_ledger_source::PageError;
use radixd_sync::SyncError;

/// Why the follower stopped; the texts are the failing part's own words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Failure {
    /// The node has pruned `version`, the next the index in `dir` needs: only filling the
    /// index again gets it out.
    Pruned { version: u64, dir: String },
    /// The node's build serves the stream in its older form.
    OldNode,
    /// The node did not answer, or not with a page.
    NoAnswer(String),
    /// The page failed a check; nothing of it was used.
    BadPage(String),
    /// The index could not be read or written, or the request not made.
    Index(String),
}

impl Failure {
    pub(super) fn of(error: SyncError, dir: &str) -> Self {
        match error {
            SyncError::Pruned { from } => Self::Pruned {
                version: from,
                dir: dir.to_owned(),
            },
            SyncError::Page(PageError::HexFields) => Self::OldNode,
            SyncError::Http(why) => Self::NoAnswer(why),
            SyncError::Page(why) => Self::BadPage(format!("{why:?}")),
            SyncError::Request(why) => Self::Index(format!("{why:?}")),
            SyncError::Pipeline(why) => Self::Index(format!("{why:?}")),
        }
    }

    /// The failure and what comes next, in the catalog's language.
    pub(super) fn describe(&self, catalog: &Catalog) -> String {
        let why = |id, detail: &str| catalog.text(id, &[("detail", Arg::Text(detail))]);
        let reason = match self {
            Self::Pruned { version, dir } => {
                return catalog.text(
                    "run-index-pruned",
                    &[
                        ("version", Arg::Text(&version.to_string())),
                        ("dir", Arg::Text(dir)),
                    ],
                );
            }
            Self::OldNode => catalog.text("run-index-old-node", &[]),
            Self::NoAnswer(detail) => why("run-index-no-answer", detail),
            Self::BadPage(detail) => why("run-index-bad-page", detail),
            Self::Index(detail) => why("run-index-own-error", detail),
        };
        catalog.text("run-index-sync-error", &[("reason", Arg::Text(&reason))])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each failure reads in each language with what the operator needs, and never as the
    /// name of a Rust value where the program knows what it means.
    #[test]
    fn every_failure_is_told_in_words_with_its_way_out() {
        let of = |error| Failure::of(error, "/index/here");
        let page = |e| of(SyncError::Page(e));
        for (failure, holds) in [
            (
                of(SyncError::Pruned { from: 575_632_399 }),
                vec!["575632399", "/index/here", "[index] start"],
            ),
            (page(PageError::HexFields), vec!["radixd"]),
            (
                of(SyncError::Http("refused".into())),
                vec!["refused", "5 s"],
            ),
            (page(PageError::BadVersion(-3)), vec!["-3", "5 s"]),
            (
                of(SyncError::Request(
                    radixd_ledger_source::RequestError::BadLimit(0),
                )),
                vec!["BadLimit", "5 s"],
            ),
            (
                of(SyncError::Pipeline(radixd_indexer::PipelineError::Store(
                    radixd_index_store::StoreError::BadCursor,
                ))),
                vec!["BadCursor", "5 s"],
            ),
        ] {
            for lang in radixd_i18n::Lang::ALL {
                let text = failure.describe(&Catalog::new(lang).unwrap());
                for part in &holds {
                    assert!(text.contains(part), "{lang:?}: {part} not in {text}");
                }
                let raw = ["HexFields", "Pruned", "run-index-", "{$", "{ $"];
                assert!(!raw.iter().any(|r| text.contains(r)), "{lang:?}: {text}");
            }
        }
    }

    /// A node that has pruned what the index needs: told as that, with the index's folder.
    #[test]
    fn an_index_the_node_has_pruned_past_is_told_so() {
        let node = super::super::tests::node_answering("410 Gone", "{}");
        let dir = tempfile::tempdir().unwrap();
        let dir_text = dir.path().to_str().unwrap();
        let index = start(&super::super::tests::settings(
            dir_text,
            "127.0.0.1:0",
            &node,
        ))
        .unwrap();
        let events = super::super::tests::events_until(&index, |e| !e.is_empty());
        let expected = Failure::Pruned {
            version: 1,
            dir: dir_text.to_owned(),
        };
        assert_eq!(events, [Event::SyncError(expected)]);
    }
}
