//! Packages' code, as the Gateway's `PackageCodeProcessor` keeps it: which code hashes each
//! transaction wrote (their VM type or original code) in the order it first meets them, and the
//! original code itself, which the index keeps once per hash.

use radix_common::prelude::*;
use radix_engine_interface::blueprints::package::CodeHash;
use radixd_ledger_types::LedgerTransactionReceipt;

use crate::partition::{Pass, changes_in, package_entries, written};
use crate::versioned::decode_versioned;
use crate::{NotAnEntry, PACKAGE_VM_TYPE_PARTITION, entry_payload};

/// A package's partition of original code (`PackageCodeOriginalCodeEntrySubstate`), keyed by
/// code hash, next to the VM types'.
pub const PACKAGE_ORIGINAL_CODE_PARTITION: u8 = PACKAGE_VM_TYPE_PARTITION + 1;

/// One code hash one transaction wrote for a package.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeTouch {
    /// The code's hash.
    pub hash: [u8; 32],
    /// Its VM type and original code were deleted (the Gateway then drops it from the page).
    pub deleted: bool,
}

/// A code hash from a VM type or original code entry's key (`CodeHash` SBOR).
#[must_use]
pub fn code_hash_of_key(key: &[u8]) -> Option<[u8; 32]> {
    scrypto_decode::<CodeHash>(key).ok().map(|h| h.0.0)
}

/// The code hashes each package one transaction wrote, in the order the Gateway first meets
/// them: its `PackageCodeProcessor` visits the Core API's created substates, then its updated
/// ones, each in the receipt's order, then the deleted ones, and keeps a hash where it first
/// appears in partitions 69 (VM type) and 70 (original code). A hash is deleted when its
/// substates are deleted (the Gateway refuses a transaction deleting one and not the other).
/// Packages come in the order they first appear.
#[must_use]
pub fn code_touches(receipt: &LedgerTransactionReceipt) -> Vec<(NodeId, Vec<CodeTouch>)> {
    let mut out: IndexMap<NodeId, Vec<CodeTouch>> = index_map_new();
    let partitions = PACKAGE_VM_TYPE_PARTITION..=PACKAGE_ORIGINAL_CODE_PARTITION;
    for (node, key, pass) in package_entries(receipt, partitions) {
        let Some(hash) = code_hash_of_key(key) else {
            continue;
        };
        let deleted = pass == Pass::Deleted;
        let touches = out.entry(*node).or_default();
        match touches.iter_mut().find(|t| t.hash == hash) {
            Some(t) => t.deleted |= deleted,
            None => touches.push(CodeTouch { hash, deleted }),
        }
    }
    out.into_iter().collect()
}

/// The original code an entry substate of partition 70 holds; `None` when it holds none.
/// (`PackageCodeOriginalCode` and `PackageCodeVmType` are transparent: once unversioned, the code's
/// bytes and the `VmType` themselves.)
///
/// # Errors
/// [`NotAnEntry`] when it is not such an entry.
pub fn original_code(entry: &[u8]) -> Result<Option<Vec<u8>>, NotAnEntry> {
    entry_payload(entry)?
        .map(|p| decode_versioned::<Vec<u8>>(&p))
        .transpose()
}

/// The VM type's name as the Gateway writes it (`PackageVmType`) from an entry substate of
/// partition 69; `None` when it holds none.
///
/// # Errors
/// [`NotAnEntry`] when it is not such an entry.
pub fn vm_type_name(entry: &[u8]) -> Result<Option<&'static str>, NotAnEntry> {
    use radix_engine_interface::blueprints::package::VmType;
    Ok(entry_payload(entry)?
        .map(|p| decode_versioned::<VmType>(&p))
        .transpose()?
        .map(|v| match v {
            VmType::Native => "Native",
            VmType::ScryptoV1 => "ScryptoV1",
        }))
}

/// A code hash and the original code it names.
pub type OriginalCode = ([u8; 32], Vec<u8>);

/// The original code one transaction created or updated, by code hash, in the receipt's order.
///
/// # Errors
/// [`NotAnEntry`] when a substate of partition 70 is not an entry.
pub fn original_codes(receipt: &LedgerTransactionReceipt) -> Result<Vec<OriginalCode>, NotAnEntry> {
    let partition = PartitionNumber(PACKAGE_ORIGINAL_CODE_PARTITION);
    let mut out = Vec::new();
    for (_, entries) in changes_in(receipt, EntityType::GlobalPackage, partition) {
        for (key, change) in entries {
            let (SubstateKey::Map(key), Some(new)) = (key, written(change)) else {
                continue;
            };
            let Some(hash) = code_hash_of_key(key) else {
                continue;
            };
            if let Some(code) = original_code(new)? {
                out.push((hash, code));
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
#[path = "package_code_tests.rs"]
mod tests;
