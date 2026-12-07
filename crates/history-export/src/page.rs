//! One page of the N10a stream, as JSON from the node and as decoded rows.

use serde::Deserialize;

/// A transaction of the stream, as the node sends it.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Item {
    state_version: u64,
    raw_ledger_transaction_hex: String,
    ledger_receipt_sbor_hex: String,
    identifiers_sbor_hex: String,
}

/// A page, as the node sends it.
#[derive(Debug, Clone, Deserialize)]
pub struct Page {
    /// The highest version the node has.
    pub max_ledger_state_version: u64,
    /// Where the next page starts; absent at the top of the ledger.
    pub next_state_version: Option<u64>,
    transactions: Vec<Item>,
}

impl Page {
    /// Parses the node's JSON.
    ///
    /// # Errors
    /// [`PageError::Json`] when the body is not a page.
    pub fn parse(body: &str) -> Result<Self, PageError> {
        serde_json::from_str(body).map_err(|_| PageError::Json)
    }
}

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

/// Why a page could not be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageError {
    /// The node could not be reached or answered with an error status.
    Http(String),
    /// The body is not a page.
    Json,
    /// A hex field is not hex.
    Hex {
        /// The version it belongs to.
        version: u64,
    },
    /// Versions are not consecutive from the requested start.
    Gap {
        /// The version expected.
        expected: u64,
        /// The version found.
        found: u64,
    },
    /// The node returned nothing where versions should exist.
    Empty {
        /// The version asked from.
        from: u64,
    },
}

/// Where pages come from: the node over HTTP in the binary, a fake in the tests.
pub trait LedgerPages {
    /// Up to `limit` transactions from `from`.
    ///
    /// # Errors
    /// [`PageError`] when the page cannot be had.
    fn page(&self, from: u64, limit: u32) -> Result<Page, PageError>;
}

/// The page's rows, checked to start at `from` and run without gaps.
///
/// # Errors
/// [`PageError::Hex`] or [`PageError::Gap`].
pub fn decode_page(page: &Page, from: u64) -> Result<Vec<Row>, PageError> {
    let mut rows = Vec::with_capacity(page.transactions.len());
    for (expected, item) in (from..).zip(page.transactions.iter()) {
        if item.state_version != expected {
            return Err(PageError::Gap {
                expected,
                found: item.state_version,
            });
        }
        let hex = |s: &str| {
            hex::decode(s).map_err(|_| PageError::Hex {
                version: item.state_version,
            })
        };
        rows.push(Row {
            state_version: item.state_version,
            raw_ledger_transaction: hex(&item.raw_ledger_transaction_hex)?,
            ledger_receipt_sbor: hex(&item.ledger_receipt_sbor_hex)?,
            identifiers_sbor: hex(&item.identifiers_sbor_hex)?,
        });
    }
    Ok(rows)
}
