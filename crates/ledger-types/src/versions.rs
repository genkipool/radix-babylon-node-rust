//! The version wrappers the receipt and the identifiers are encoded in.
//!
//! They are apart from the types they wrap because `sbor`'s macro writes the enums, traits and
//! aliases itself and takes no documentation for them: the exception below covers nothing else.
#![expect(missing_docs, reason = "written by sbor's macro, which takes no docs")]

use radix_common::prelude::*;
use sbor::{define_single_versioned, define_versioned};

use crate::{
    CommittedTransactionIdentifiersV1, CommittedTransactionIdentifiersV2,
    LedgerTransactionReceiptV1,
};

define_single_versioned! {
    #[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
    pub VersionedLedgerTransactionReceipt(LedgerTransactionReceiptVersions) => LedgerTransactionReceipt = LedgerTransactionReceiptV1
}

define_versioned! {
    #[derive(Debug, Clone, PartialEq, Eq, Sbor)]
    pub VersionedCommittedTransactionIdentifiers(CommittedTransactionIdentifiersVersions) {
        previous_versions: [
            1 => CommittedTransactionIdentifiersV1: { updates_to: 2 },
        ],
        latest_version: {
            2 => CommittedTransactionIdentifiers = CommittedTransactionIdentifiersV2,
        },
    }
}
