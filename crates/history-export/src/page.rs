//! Pages of the N10a stream, read through `radixd-ledger-source`: the same checks the follow
//! reader makes (start, no gap, under the top, the next page named), and the rows they carry.

pub use radixd_ledger_source::{Page, RequestError, parse_page, request};

/// One transaction, with its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// The state version it produced.
    pub state_version: u64,
    /// `RawLedgerTransaction` bytes.
    pub raw_ledger_transaction: Vec<u8>,
    /// SBOR of `VersionedLedgerTransactionReceipt`.
    pub ledger_receipt_sbor: Vec<u8>,
    /// SBOR of `VersionedCommittedTransactionIdentifiers`.
    pub identifiers_sbor: Vec<u8>,
}

impl From<radixd_ledger_source::Transaction> for Row {
    fn from(t: radixd_ledger_source::Transaction) -> Self {
        Self {
            state_version: t.state_version,
            raw_ledger_transaction: t.raw,
            ledger_receipt_sbor: t.receipt,
            identifiers_sbor: t.identifiers,
        }
    }
}

/// Why a page could not be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageError {
    /// The request cannot be made: a version or limit the stream does not take.
    BadRequest(RequestError),
    /// The node could not be reached or answered with an error status.
    Http(String),
    /// The node does not serve its ledger, as the official releases do not.
    NotServed,
    /// The node has pruned the versions asked for.
    Pruned {
        /// The version asked from.
        from: u64,
    },
    /// The node's answer failed a check; nothing of it is used.
    Refused(radixd_ledger_source::PageError),
    /// The node returned nothing where versions should exist.
    Empty {
        /// The version asked from.
        from: u64,
    },
}

/// Where pages come from: the node over HTTP in the binary, a fake in the tests.
pub trait LedgerPages {
    /// Up to `limit` transactions from `from`, checked.
    ///
    /// # Errors
    /// [`PageError`] when the page cannot be had or is refused.
    fn page(&self, from: u64, limit: u32) -> Result<Page, PageError>;
}

/// The page's rows, in version order.
#[must_use]
pub fn rows(page: Page) -> Vec<Row> {
    page.transactions.into_iter().map(Row::from).collect()
}
