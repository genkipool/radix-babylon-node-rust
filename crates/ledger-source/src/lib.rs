//! The ledger as the node's N10a stream serves it (`POST /core/stream/ledger-transactions`):
//! the request for a page, the page checked before anything is believed, and the cursor that
//! walks the ledger page by page. No I/O: the caller sends the request and hands back the body.
//!
//! The node is not trusted for the content. A page is refused unless its versions start where
//! they were asked for, follow each other without a gap, stay under the ledger's top, and say
//! where the next page starts exactly when one is left. The bytes are canonical SBOR, which the
//! ingester decodes and checks against the ledger roots the page states.
// Its numbers come from outside: every sum says what it does when it does not fit.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![warn(missing_docs)]

use base64::Engine as _;
use serde::Deserialize;

/// Where the stream is served, under the Core API's address.
pub const STREAM_PATH: &str = "/core/stream/ledger-transactions";
/// The most transactions the node returns in one page.
pub const MAX_LIMIT: u32 = 1000;
/// The largest page body accepted: genesis pages carry hundreds of megabytes of base64.
pub const MAX_PAGE_BYTES: usize = 2 << 30;

/// One committed transaction, as consensus hashed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transaction {
    /// The state version it produced.
    pub state_version: u64,
    /// `RawLedgerTransaction` bytes.
    pub raw: Vec<u8>,
    /// SBOR of `VersionedLedgerTransactionReceipt`.
    pub receipt: Vec<u8>,
    /// SBOR of `VersionedCommittedTransactionIdentifiers`.
    pub identifiers: Vec<u8>,
}

/// A page that passed every check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// The ledger's top when the node answered.
    pub max_ledger_state_version: u64,
    /// Where the next page starts; `None` when this one reached the top.
    pub next_state_version: Option<u64>,
    /// The transactions, from the version asked for, without a gap.
    pub transactions: Vec<Transaction>,
}

/// Why a page was refused. Nothing of a refused page is used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageError {
    /// Larger than the caller allows.
    TooLarge {
        /// The body's size.
        bytes: usize,
        /// The most the caller reads.
        max: usize,
    },
    /// Not the JSON the stream sends.
    Malformed(String),
    /// The stream's older form, with the SBOR in hex: the node build of radixd F1 serves it,
    /// and this one reads base64 (node build of radixd F2 on). The node must be updated.
    HexFields,
    /// A version that is zero, negative or past what a ledger can hold.
    BadVersion(i64),
    /// The page starts somewhere other than where it was asked to.
    WrongStart {
        /// The version asked from.
        asked: u64,
        /// The version the page says it starts at.
        got: u64,
    },
    /// More transactions than were asked for.
    TooMany {
        /// The limit asked for.
        asked: u32,
        /// How many came.
        got: usize,
    },
    /// A transaction out of order or a gap: `expected` was due.
    Gap {
        /// The version due.
        expected: u64,
        /// The version found.
        got: u64,
    },
    /// A transaction above the top the same page announces.
    AboveTop {
        /// The transaction's version.
        version: u64,
        /// The top the page announces.
        top: u64,
    },
    /// The next page's start is not right after the last transaction, or is missing while the
    /// top is not reached, or is given past it.
    WrongNext {
        /// The page's last version; `None` for an empty page.
        last: Option<u64>,
        /// The top the page announces.
        top: u64,
        /// The next start the page gives.
        next: Option<u64>,
    },
    /// A field that is not standard padded base64.
    NotBase64 {
        /// The transaction's version.
        version: u64,
        /// The field's name in the stream.
        field: &'static str,
    },
}

/// Why a request could not be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestError {
    /// The first version is 0 or past what the Core API takes (`i64`).
    BadFrom(u64),
    /// The limit is outside `1..=MAX_LIMIT`.
    BadLimit(u32),
}

/// The JSON body asking for up to `limit` transactions from `from` on.
///
/// # Errors
/// A version the API cannot take, or a limit outside `1..=MAX_LIMIT`.
pub fn request(network: &str, from: u64, limit: u32) -> Result<String, RequestError> {
    if from == 0 || i64::try_from(from).is_err() {
        return Err(RequestError::BadFrom(from));
    }
    if !(1..=MAX_LIMIT).contains(&limit) {
        return Err(RequestError::BadLimit(limit));
    }
    Ok(serde_json::json!({
        "network": network,
        "from_state_version": from,
        "limit": limit,
    })
    .to_string())
}

#[derive(Deserialize)]
struct WirePage {
    from_state_version: i64,
    max_ledger_state_version: i64,
    #[serde(default)]
    next_state_version: Option<i64>,
    transactions: Vec<WireItem>,
}

#[derive(Deserialize)]
struct WireItem {
    state_version: i64,
    raw_ledger_transaction_base64: String,
    ledger_receipt_sbor_base64: String,
    identifiers_sbor_base64: String,
}

fn version(v: i64) -> Result<u64, PageError> {
    u64::try_from(v)
        .ok()
        .filter(|&v| v > 0)
        .ok_or(PageError::BadVersion(v))
}

fn decode(text: &str, version: u64, field: &'static str) -> Result<Vec<u8>, PageError> {
    base64::engine::general_purpose::STANDARD
        .decode(text)
        .map_err(|_| PageError::NotBase64 { version, field })
}

fn contains(body: &[u8], needle: &[u8]) -> bool {
    body.windows(needle.len()).any(|w| w == needle)
}

/// Checks the answer to `request(_, from, limit)` and decodes it.
///
/// # Errors
/// Any of [`PageError`]: the page is then not used at all.
pub fn parse_page(body: &[u8], from: u64, limit: u32, max_bytes: usize) -> Result<Page, PageError> {
    if body.len() > max_bytes {
        return Err(PageError::TooLarge {
            bytes: body.len(),
            max: max_bytes,
        });
    }
    let wire: WirePage = serde_json::from_slice(body).map_err(|e| {
        if contains(body, br#""raw_ledger_transaction_hex""#) {
            PageError::HexFields
        } else {
            PageError::Malformed(e.to_string())
        }
    })?;
    let got = version(wire.from_state_version)?;
    if got != from {
        return Err(PageError::WrongStart { asked: from, got });
    }
    let top = u64::try_from(wire.max_ledger_state_version)
        .map_err(|_| PageError::BadVersion(wire.max_ledger_state_version))?;
    if wire.transactions.len() > limit as usize {
        return Err(PageError::TooMany {
            asked: limit,
            got: wire.transactions.len(),
        });
    }
    let mut transactions = Vec::with_capacity(wire.transactions.len());
    let mut expected = from;
    for item in wire.transactions {
        let v = version(item.state_version)?;
        if v != expected {
            return Err(PageError::Gap { expected, got: v });
        }
        if v > top {
            return Err(PageError::AboveTop { version: v, top });
        }
        transactions.push(Transaction {
            state_version: v,
            raw: decode(
                &item.raw_ledger_transaction_base64,
                v,
                "raw_ledger_transaction_base64",
            )?,
            receipt: decode(
                &item.ledger_receipt_sbor_base64,
                v,
                "ledger_receipt_sbor_base64",
            )?,
            identifiers: decode(&item.identifiers_sbor_base64, v, "identifiers_sbor_base64")?,
        });
        expected = v.saturating_add(1);
    }
    let last = transactions.last().map(|t| t.state_version);
    let next = wire.next_state_version.map(version).transpose()?;
    let reached_top = last.map_or(from > top, |l| l == top);
    let right = match (last, next) {
        (Some(l), Some(n)) => !reached_top && n == l.saturating_add(1),
        (_, None) => reached_top,
        (None, Some(_)) => false,
    };
    if !right {
        return Err(PageError::WrongNext { last, top, next });
    }
    Ok(Page {
        max_ledger_state_version: top,
        next_state_version: next,
        transactions,
    })
}

/// Walks the ledger from a version on, one checked page at a time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cursor {
    network: String,
    next: u64,
    limit: u32,
    max_bytes: usize,
    top: Option<u64>,
}

impl Cursor {
    /// Starts at `from`, asking `limit` transactions a page and refusing bodies over `max_bytes`.
    ///
    /// # Errors
    /// The same as [`request`].
    pub fn new(
        network: &str,
        from: u64,
        limit: u32,
        max_bytes: usize,
    ) -> Result<Self, RequestError> {
        request(network, from, limit)?;
        Ok(Self {
            network: network.to_owned(),
            next: from,
            limit,
            max_bytes,
            top: None,
        })
    }

    /// The first version the next page will hold.
    #[must_use]
    pub const fn next_version(&self) -> u64 {
        self.next
    }

    /// Whether the last page reached the ledger's top as the node saw it then.
    #[must_use]
    pub fn caught_up(&self) -> bool {
        self.top.is_some_and(|top| self.next > top)
    }

    /// The body to send for the next page.
    ///
    /// # Errors
    /// Only once the cursor has walked past what the API can address.
    pub fn request(&self) -> Result<String, RequestError> {
        request(&self.network, self.next, self.limit)
    }

    /// Checks the node's answer to [`Self::request`]; on success the cursor moves past the page.
    /// A refused page leaves it where it was, so the same page is asked again.
    ///
    /// # Errors
    /// Any of [`PageError`].
    pub fn accept(&mut self, body: &[u8]) -> Result<Page, PageError> {
        let page = parse_page(body, self.next, self.limit, self.max_bytes)?;
        if let Some(last) = page.transactions.last() {
            self.next = last.state_version.saturating_add(1);
        }
        self.top = Some(page.max_ledger_state_version);
        Ok(page)
    }
}

#[cfg(test)]
mod tests;
