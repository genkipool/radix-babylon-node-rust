//! The accounts and resources a manifest uses, by the rules of the toolkit's analysers
//! (`manifest_analysis::data_retrieval`: `account_interactions`, `presented_proofs` and
//! `entities_requiring_auth`) and its `extract_addresses`.

use std::collections::BTreeSet;

use radix_common::prelude::*;
use radix_engine_interface::prelude::*;
use radix_transactions::manifest::static_resource_movements::{
    AccountBlueprintInvocation, AccountBlueprintMethod, AccountLockerBlueprintInvocation,
    AccountLockerBlueprintMethod, MetadataBlueprintInvocation, MetadataBlueprintMethod,
    ResolvedDynamicAddress, RoleAssignmentBlueprintInvocation, RoleAssignmentBlueprintMethod,
    TypedManifestNativeInvocation as Native,
};
use radix_transactions::manifest::{AnyInstruction, ReadableManifest};
use radix_transactions::model::UserTransaction;
use radix_transactions::prelude::{TransactionManifestV1, TransactionManifestV2};
use sbor::traversal::{ExpectedStart, TerminalValueRef, TraversalEvent, VecTraverserConfig};

use crate::classes::{Named, blueprint_of, named_blueprints};

/// The accounts and resources a manifest uses. Only what it names by its address: one the
/// manifest itself allocates has none yet, and the Gateway leaves it out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ManifestUses {
    /// Accounts asked to deposit something, whether or not they may refuse it.
    pub deposited_into: BTreeSet<NodeId>,
    /// Accounts something is withdrawn from.
    pub withdrawn_from: BTreeSet<NodeId>,
    /// Resources an account is asked for a proof of.
    pub badges: BTreeSet<NodeId>,
    /// Accounts with a call only their owner may make.
    pub owner_calls: BTreeSet<NodeId>,
    /// Every resource written anywhere in the instructions.
    pub resources: BTreeSet<NodeId>,
}

/// The uses of a user transaction's manifest (its root intent's, in a V2 one); `None` when a
/// call to a native blueprint does not read, which the engine refuses too.
pub fn manifest_uses(transaction: &UserTransaction) -> Option<ManifestUses> {
    match transaction {
        UserTransaction::V1(transaction) => {
            let intent = &transaction.signed_intent.intent;
            uses_of(
                &TransactionManifestV1::from_intent(intent),
                &intent.instructions,
            )
        }
        UserTransaction::V2(transaction) => {
            let intent = &transaction
                .signed_transaction_intent
                .transaction_intent
                .root_intent_core;
            uses_of(
                &TransactionManifestV2::from_intent_core(intent),
                &intent.instructions,
            )
        }
    }
}

fn uses_of(
    manifest: &impl ReadableManifest,
    encodable: &impl ManifestEncode,
) -> Option<ManifestUses> {
    let instructions: Vec<AnyInstruction> = manifest.iter_cloned_instructions().collect();
    let named = named_blueprints(&instructions);
    let mut uses = ManifestUses {
        resources: resources_in(&manifest_encode(encodable).ok()?)?,
        ..ManifestUses::default()
    };
    for instruction in &instructions {
        let (address, module, method, args) = match instruction {
            AnyInstruction::CallMethod(c) => (c.address, ModuleId::Main, &c.method_name, &c.args),
            AnyInstruction::CallRoyaltyMethod(c) => {
                (c.address, ModuleId::Royalty, &c.method_name, &c.args)
            }
            AnyInstruction::CallMetadataMethod(c) => {
                (c.address, ModuleId::Metadata, &c.method_name, &c.args)
            }
            AnyInstruction::CallRoleAssignmentMethod(c) => {
                (c.address, ModuleId::RoleAssignment, &c.method_name, &c.args)
            }
            _ => continue,
        };
        let Some(receiver) = called_on(address, &named) else {
            continue;
        };
        if let Some(call) = Native::from_method_invocation(&receiver, module, method, args).ok()? {
            uses.add(&receiver, &call);
        }
    }
    Some(uses)
}

fn called_on(
    address: ManifestGlobalAddress,
    named: &Named,
) -> Option<ResolvedDynamicAddress<GlobalAddress>> {
    match address {
        ManifestGlobalAddress::Static(address) => {
            Some(ResolvedDynamicAddress::StaticAddress(address))
        }
        ManifestGlobalAddress::Named(address) => blueprint_of(named, address).map(|blueprint| {
            ResolvedDynamicAddress::BlueprintResolvedFromNamedAddress(blueprint.clone(), address)
        }),
    }
}

impl ManifestUses {
    fn add(&mut self, receiver: &ResolvedDynamicAddress<GlobalAddress>, call: &Native) {
        // The account called, when it is one with an address already.
        let account = match receiver {
            ResolvedDynamicAddress::StaticAddress(address) => {
                Some(address.into_node_id()).filter(|id| {
                    id.entity_type()
                        .is_some_and(|kind| kind.is_global_account())
                })
            }
            ResolvedDynamicAddress::BlueprintResolvedFromNamedAddress(..) => None,
        };
        match call {
            Native::AccountBlueprintInvocation(AccountBlueprintInvocation::Method(method)) => {
                self.add_account_call(account, method);
            }
            Native::AccountLockerBlueprintInvocation(AccountLockerBlueprintInvocation::Method(
                method,
            )) => {
                use AccountLockerBlueprintMethod as M;
                let claimant = match method {
                    M::Claim(input) => input.claimant.0,
                    M::ClaimNonFungibles(input) => input.claimant.0,
                    M::Store(_)
                    | M::Airdrop(_)
                    | M::Recover(_)
                    | M::RecoverNonFungibles(_)
                    | M::GetAmount(_)
                    | M::GetNonFungibleLocalIds(_) => return,
                };
                if let ManifestComponentAddress::Static(claimant) = claimant {
                    self.owner_calls.insert(claimant.into_node_id());
                }
            }
            Native::RoleAssignmentBlueprintInvocation(
                RoleAssignmentBlueprintInvocation::Method(method),
            ) => {
                use RoleAssignmentBlueprintMethod as M;
                match method {
                    M::SetOwner(_) | M::LockOwner(_) | M::Set(_) => {
                        self.owner_calls.extend(account)
                    }
                    M::Get(_) | M::GetOwnerRole(_) => {}
                }
            }
            Native::MetadataBlueprintInvocation(MetadataBlueprintInvocation::Method(method)) => {
                use MetadataBlueprintMethod as M;
                match method {
                    M::Set(_) | M::Lock(_) | M::Remove(_) => self.owner_calls.extend(account),
                    M::Get(_) => {}
                }
            }
            // Each of its methods is the owner's.
            Native::ComponentRoyaltyBlueprintInvocation(_) => self.owner_calls.extend(account),
            _ => {}
        }
    }

    fn add_account_call(&mut self, account: Option<NodeId>, method: &AccountBlueprintMethod) {
        use AccountBlueprintMethod as M;
        match method {
            M::Withdraw(_)
            | M::WithdrawNonFungibles(_)
            | M::LockFeeAndWithdraw(_)
            | M::LockFeeAndWithdrawNonFungibles(_) => {
                self.withdrawn_from.extend(account);
                self.owner_calls.extend(account);
            }
            M::Deposit(_) | M::DepositBatch(_) => {
                self.deposited_into.extend(account);
                self.owner_calls.extend(account);
            }
            M::TryDepositOrRefund(_)
            | M::TryDepositBatchOrRefund(_)
            | M::TryDepositOrAbort(_)
            | M::TryDepositBatchOrAbort(_) => self.deposited_into.extend(account),
            M::CreateProofOfAmount(input) => self.add_proof(account, input.resource_address),
            M::CreateProofOfNonFungibles(input) => self.add_proof(account, input.resource_address),
            M::Securify(_)
            | M::LockFee(_)
            | M::LockContingentFee(_)
            | M::Burn(_)
            | M::BurnNonFungibles(_)
            | M::SetDefaultDepositRule(_)
            | M::SetResourcePreference(_)
            | M::RemoveResourcePreference(_)
            | M::AddAuthorizedDepositor(_)
            | M::RemoveAuthorizedDepositor(_) => self.owner_calls.extend(account),
            M::Balance(_) | M::NonFungibleLocalIds(_) | M::HasNonFungible(_) => {}
        }
    }

    fn add_proof(&mut self, account: Option<NodeId>, resource: ManifestResourceAddress) {
        self.owner_calls.extend(account);
        if let ManifestResourceAddress::Static(resource) = resource {
            self.badges.insert(resource.into_node_id());
        }
    }
}

/// The addresses of resources in an encoded manifest value.
fn resources_in(encoded: &[u8]) -> Option<BTreeSet<NodeId>> {
    let config = VecTraverserConfig {
        max_depth: MANIFEST_SBOR_V1_MAX_DEPTH,
        check_exact_end: true,
    };
    let start = ExpectedStart::PayloadPrefix(MANIFEST_SBOR_V1_PAYLOAD_PREFIX);
    let mut traverser = ManifestTraverser::new(encoded, start, config);
    let mut resources = BTreeSet::new();
    loop {
        match traverser.next_event().event {
            TraversalEvent::TerminalValue(TerminalValueRef::Custom(value)) => {
                if let ManifestCustomValue::Address(ManifestAddress::Static(id)) = value.0
                    && id.entity_type().is_some_and(|kind| {
                        matches!(
                            kind,
                            EntityType::GlobalFungibleResourceManager
                                | EntityType::GlobalNonFungibleResourceManager
                        )
                    })
                {
                    resources.insert(id);
                }
            }
            TraversalEvent::End => return Some(resources),
            TraversalEvent::DecodeError(_) => return None,
            _ => {}
        }
    }
}

#[cfg(test)]
#[path = "uses_tests.rs"]
mod tests;
