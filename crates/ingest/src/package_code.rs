//! Packages' code, as the Gateway's `PackageCodeProcessor` keeps it: which code hashes each
//! transaction wrote (their VM type or original code) in the order it first meets them, and the
//! original code itself, which the index keeps once per hash.

use radix_common::prelude::*;
use radix_engine_interface::blueprints::package::CodeHash;
use radixd_ledger_types::{LedgerTransactionReceipt, SubstateChangeAction};

use crate::{NotAnEntry, PACKAGE_VM_TYPE_PARTITION, entry_payload};

/// A package's partition of original code (`PackageCodeOriginalCodeEntrySubstate`), keyed by
/// code hash, next to the VM types'.
pub const PACKAGE_ORIGINAL_CODE_PARTITION: u8 = PACKAGE_VM_TYPE_PARTITION + 1;

/// One code hash one transaction wrote for a package.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeTouch {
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
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Pass {
        Created,
        Updated,
        Deleted,
    }
    let mut out: Vec<(NodeId, Vec<CodeTouch>)> = Vec::new();
    for pass in [Pass::Created, Pass::Updated, Pass::Deleted] {
        for (node, partitions) in &receipt.state_changes.substate_level_changes.by_node_id {
            if node.entity_type() != Some(EntityType::GlobalPackage) {
                continue;
            }
            for (partition, entries) in partitions {
                if !(PACKAGE_VM_TYPE_PARTITION..=PACKAGE_ORIGINAL_CODE_PARTITION)
                    .contains(&partition.0)
                {
                    continue;
                }
                for (key, change) in entries {
                    let this = match change {
                        SubstateChangeAction::Create { .. } => Pass::Created,
                        SubstateChangeAction::Update { .. } => Pass::Updated,
                        SubstateChangeAction::Delete { .. } => Pass::Deleted,
                    };
                    let SubstateKey::Map(key) = key else {
                        continue;
                    };
                    let Some(hash) = code_hash_of_key(key).filter(|_| this == pass) else {
                        continue;
                    };
                    let at = match out.iter().position(|(n, _)| n == node) {
                        Some(at) => at,
                        None => {
                            out.push((*node, Vec::new()));
                            out.len() - 1
                        }
                    };
                    let Some((_, touches)) = out.get_mut(at) else {
                        continue;
                    };
                    match touches.iter_mut().find(|t| t.hash == hash) {
                        Some(t) => t.deleted |= pass == Pass::Deleted,
                        None => touches.push(CodeTouch {
                            hash,
                            deleted: pass == Pass::Deleted,
                        }),
                    }
                }
            }
        }
    }
    out
}

/// A versioned payload's inner value (`Enum { version, [value] }`). `PackageCodeOriginalCode`
/// and `PackageCodeVmType` are transparent: the code's bytes and the `VmType` themselves.
fn versioned<T: ScryptoDecode>(payload: &[u8]) -> Result<T, NotAnEntry> {
    let ScryptoValue::Enum { fields, .. } =
        scrypto_decode::<ScryptoValue>(payload).map_err(|_| NotAnEntry)?
    else {
        return Err(NotAnEntry);
    };
    let [inner] = <[ScryptoValue; 1]>::try_from(fields).map_err(|_| NotAnEntry)?;
    let bytes = scrypto_encode(&inner).map_err(|_| NotAnEntry)?;
    scrypto_decode(&bytes).map_err(|_| NotAnEntry)
}

/// The original code an entry substate of partition 70 holds; `None` when it holds none.
///
/// # Errors
/// [`NotAnEntry`] when it is not such an entry.
pub fn original_code(entry: &[u8]) -> Result<Option<Vec<u8>>, NotAnEntry> {
    entry_payload(entry)?
        .map(|p| versioned::<Vec<u8>>(&p))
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
        .map(|p| versioned::<VmType>(&p))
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
    let mut out = Vec::new();
    for (node, partitions) in &receipt.state_changes.substate_level_changes.by_node_id {
        if node.entity_type() != Some(EntityType::GlobalPackage) {
            continue;
        }
        for (partition, entries) in partitions {
            if partition.0 != PACKAGE_ORIGINAL_CODE_PARTITION {
                continue;
            }
            for (key, change) in entries {
                let (
                    SubstateKey::Map(key),
                    SubstateChangeAction::Create { new } | SubstateChangeAction::Update { new, .. },
                ) = (key, change)
                else {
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
    }
    Ok(out)
}

#[cfg(test)]
#[path = "package_code_tests.rs"]
mod tests;
