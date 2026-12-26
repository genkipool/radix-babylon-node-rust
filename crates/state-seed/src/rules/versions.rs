//! The version wrapper the node stores its ancestry records in.
//!
//! It is apart from the type it wraps because `sbor`'s macro writes the enums, traits and
//! aliases itself and takes no documentation for them: the exception below covers nothing else.
#![expect(missing_docs, reason = "written by sbor's macro, which takes no docs")]

use radix_common::prelude::*;
use sbor::define_single_versioned;

use super::AncestryRecordV1;

define_single_versioned! {
    #[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
    pub VersionedAncestryRecord(AncestryRecordVersions) => AncestryRecord = AncestryRecordV1
}
