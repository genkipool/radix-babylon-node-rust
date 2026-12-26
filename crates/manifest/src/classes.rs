//! `manifest_classes`: what kinds of transaction a manifest is, by the rules of the Radix
//! Engine Toolkit the Gateway asks (2.3.5, `manifest_analysis::classification`). A manifest is
//! of a class when the class permits every instruction and what the class requires is there;
//! the most specific class goes first. The Gateway keeps the classes the toolkit of the day
//! gave when it took the transaction, so for old ones it may answer by older rules.

use std::collections::BTreeSet;

use radix_common::prelude::*;
use radix_engine_interface::blueprints::access_controller::ACCESS_CONTROLLER_CREATE_PROOF_IDENT;
use radix_engine_interface::blueprints::account::*;
use radix_engine_interface::blueprints::consensus_manager::*;
use radix_engine_interface::blueprints::locker::ACCOUNT_LOCKER_BLUEPRINT;
use radix_engine_interface::blueprints::pool::{
    ONE_RESOURCE_POOL_CONTRIBUTE_IDENT, ONE_RESOURCE_POOL_REDEEM_IDENT,
};
use radix_engine_interface::prelude::*;
use radix_transactions::manifest::static_resource_movements::{
    AccountBlueprintInvocation, AccountBlueprintMethod, ResolvedDynamicAddress,
    StaticResourceMovementsOutput, StaticResourceMovementsVisitor, TypedManifestNativeInvocation,
};
use radix_transactions::manifest::{
    AnyInstruction, CallMethod, ReadableManifest, StaticManifestInterpreter, ValidationRuleset,
};
use radix_transactions::model::UserTransaction;
use radix_transactions::prelude::{TransactionManifestV1, TransactionManifestV2};

mod movements;

use movements::{Movements, Withdrawn, movements};

/// A `ManifestClass` of the Gateway API.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManifestClass {
    /// Stakes XRD withdrawn from an account.
    ValidatorStake,
    /// Gives stake units back to a validator.
    ValidatorUnstake,
    /// Claims unstaked XRD.
    ValidatorClaim,
    /// Contributes to a pool.
    PoolContribution,
    /// Gives pool units back to a pool.
    PoolRedemption,
    /// Changes who may deposit what into an account.
    AccountDepositSettingsUpdate,
    /// Moves resources between accounts and does nothing else.
    Transfer,
    /// Any manifest a wallet can summarise.
    General,
}

/// Every class, in the order they are answered.
const CLASSES: [ManifestClass; 8] = [
    ManifestClass::ValidatorStake,
    ManifestClass::ValidatorUnstake,
    ManifestClass::ValidatorClaim,
    ManifestClass::PoolContribution,
    ManifestClass::PoolRedemption,
    ManifestClass::AccountDepositSettingsUpdate,
    ManifestClass::Transfer,
    ManifestClass::General,
];

/// What a method is called on, as far as the classes tell receivers apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Receiver {
    Account,
    AccessController,
    Validator,
    Pool,
    /// A component of a package of anyone's, or an account locker: any method will do.
    Component,
    Other,
}

/// An instruction, as far as the classes tell them apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step<'a> {
    Worktop,
    Proof,
    Burn,
    AllocateAddress,
    Function,
    Method(Receiver, &'a str),
    Other,
}

fn receiver_of(kind: Option<EntityType>) -> Receiver {
    match kind {
        Some(
            EntityType::GlobalAccount
            | EntityType::GlobalPreallocatedSecp256k1Account
            | EntityType::GlobalPreallocatedEd25519Account,
        ) => Receiver::Account,
        Some(EntityType::GlobalAccessController) => Receiver::AccessController,
        Some(EntityType::GlobalValidator) => Receiver::Validator,
        Some(
            EntityType::GlobalOneResourcePool
            | EntityType::GlobalTwoResourcePool
            | EntityType::GlobalMultiResourcePool,
        ) => Receiver::Pool,
        Some(EntityType::GlobalGenericComponent | EntityType::GlobalAccountLocker) => {
            Receiver::Component
        }
        _ => Receiver::Other,
    }
}

/// What an address allocated in the manifest will be. As in the toolkit, a component of a
/// package that is not native, and a pool, are not known.
fn receiver_named(blueprint: &BlueprintId) -> Receiver {
    let is = |package: PackageAddress, name: &str| {
        blueprint.package_address == package && blueprint.blueprint_name == name
    };
    if is(ACCOUNT_PACKAGE, ACCOUNT_BLUEPRINT) {
        Receiver::Account
    } else if is(ACCESS_CONTROLLER_PACKAGE, "AccessController") {
        Receiver::AccessController
    } else if is(CONSENSUS_MANAGER_PACKAGE, VALIDATOR_BLUEPRINT) {
        Receiver::Validator
    } else if is(LOCKER_PACKAGE, ACCOUNT_LOCKER_BLUEPRINT) {
        Receiver::Component
    } else {
        Receiver::Other
    }
}

/// The addresses allocated so far, by the number the manifest gives each.
pub(crate) type Named = Vec<BlueprintId>;

pub(crate) fn named_blueprints(instructions: &[AnyInstruction]) -> Named {
    instructions
        .iter()
        .filter_map(|instruction| match instruction {
            AnyInstruction::AllocateGlobalAddress(allocate) => Some(BlueprintId::new(
                &allocate.package_address,
                allocate.blueprint_name.clone(),
            )),
            _ => None,
        })
        .collect()
}

fn step<'a>(instruction: &'a AnyInstruction, named: &Named) -> Step<'a> {
    use AnyInstruction as I;
    match instruction {
        I::TakeFromWorktop(_)
        | I::TakeNonFungiblesFromWorktop(_)
        | I::TakeAllFromWorktop(_)
        | I::ReturnToWorktop(_)
        | I::AssertWorktopContainsAny(_)
        | I::AssertWorktopContains(_)
        | I::AssertWorktopContainsNonFungibles(_)
        | I::AssertWorktopResourcesOnly(_)
        | I::AssertWorktopResourcesInclude(_)
        | I::AssertNextCallReturnsOnly(_)
        | I::AssertNextCallReturnsInclude(_)
        | I::AssertBucketContents(_) => Step::Worktop,
        I::CreateProofFromBucketOfAmount(_)
        | I::CreateProofFromBucketOfNonFungibles(_)
        | I::CreateProofFromBucketOfAll(_)
        | I::CreateProofFromAuthZoneOfAmount(_)
        | I::CreateProofFromAuthZoneOfNonFungibles(_)
        | I::CreateProofFromAuthZoneOfAll(_)
        | I::CloneProof(_)
        | I::DropProof(_)
        | I::DropAuthZoneProofs(_)
        | I::DropAuthZoneRegularProofs(_)
        | I::DropAuthZoneSignatureProofs(_)
        | I::DropNamedProofs(_)
        | I::DropAllProofs(_)
        | I::PushToAuthZone(_)
        | I::PopFromAuthZone(_) => Step::Proof,
        I::BurnResource(_) => Step::Burn,
        I::AllocateGlobalAddress(_) => Step::AllocateAddress,
        I::CallFunction(_) => Step::Function,
        I::CallMethod(call) => {
            let receiver = match &call.address {
                ManifestGlobalAddress::Static(address) => {
                    receiver_of(address.as_node_id().entity_type())
                }
                ManifestGlobalAddress::Named(address) => {
                    blueprint_of(named, *address).map_or(Receiver::Other, receiver_named)
                }
            };
            Step::Method(receiver, &call.method_name)
        }
        I::CallRoyaltyMethod(_)
        | I::CallMetadataMethod(_)
        | I::CallRoleAssignmentMethod(_)
        | I::CallDirectVaultMethod(_)
        | I::YieldToParent(_)
        | I::YieldToChild(_)
        | I::VerifyParent(_) => Step::Other,
    }
}

pub(crate) fn blueprint_of(named: &Named, address: ManifestNamedAddress) -> Option<&BlueprintId> {
    named.get(usize::try_from(address.0).ok()?)
}

const DEPOSITS: [&str; 4] = [
    ACCOUNT_DEPOSIT_IDENT,
    ACCOUNT_DEPOSIT_BATCH_IDENT,
    ACCOUNT_TRY_DEPOSIT_OR_ABORT_IDENT,
    ACCOUNT_TRY_DEPOSIT_BATCH_OR_ABORT_IDENT,
];
const SETTINGS: [&str; 5] = [
    ACCOUNT_SET_DEFAULT_DEPOSIT_RULE_IDENT,
    ACCOUNT_SET_RESOURCE_PREFERENCE_IDENT,
    ACCOUNT_REMOVE_RESOURCE_PREFERENCE_IDENT,
    ACCOUNT_ADD_AUTHORIZED_DEPOSITOR_IDENT,
    ACCOUNT_REMOVE_AUTHORIZED_DEPOSITOR_IDENT,
];

impl ManifestClass {
    /// The class as the index's keys hold it: a code never given to another class.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::General => 0,
            Self::Transfer => 1,
            Self::ValidatorStake => 2,
            Self::ValidatorUnstake => 3,
            Self::ValidatorClaim => 4,
            Self::PoolContribution => 5,
            Self::PoolRedemption => 6,
            Self::AccountDepositSettingsUpdate => 7,
        }
    }

    /// The class of this name in the Gateway API.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        CLASSES.into_iter().find(|class| class.name() == name)
    }

    /// The class's name in the Gateway API.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::ValidatorStake => "ValidatorStake",
            Self::ValidatorUnstake => "ValidatorUnstake",
            Self::ValidatorClaim => "ValidatorClaim",
            Self::PoolContribution => "PoolContribution",
            Self::PoolRedemption => "PoolRedemption",
            Self::AccountDepositSettingsUpdate => "AccountDepositSettingsUpdate",
            Self::Transfer => "Transfer",
            Self::General => "General",
        }
    }

    /// Whether a manifest of this class may have such an instruction.
    fn permits(self, step: Step<'_>) -> bool {
        match step {
            Step::Proof => true,
            Step::Worktop => self != Self::AccountDepositSettingsUpdate,
            Step::AllocateAddress => matches!(self, Self::General | Self::Transfer),
            Step::Function | Step::Burn | Step::Method(Receiver::Component, _) => {
                self == Self::General
            }
            Step::Method(Receiver::Account, method) => self.permits_of_account(method),
            Step::Method(Receiver::AccessController, method) => {
                method == ACCESS_CONTROLLER_CREATE_PROOF_IDENT
            }
            Step::Method(Receiver::Validator | Receiver::Pool, _) => {
                self.does(step)
                    || self == Self::General && CLASSES.iter().any(|class| class.does(step))
            }
            Step::Method(Receiver::Other, _) | Step::Other => false,
        }
    }

    fn permits_of_account(self, method: &str) -> bool {
        match method {
            ACCOUNT_CREATE_PROOF_OF_AMOUNT_IDENT
            | ACCOUNT_CREATE_PROOF_OF_NON_FUNGIBLES_IDENT
            | ACCOUNT_LOCK_FEE_IDENT
            | ACCOUNT_LOCK_CONTINGENT_FEE_IDENT => true,
            ACCOUNT_WITHDRAW_NON_FUNGIBLES_IDENT
            | ACCOUNT_LOCK_FEE_AND_WITHDRAW_NON_FUNGIBLES_IDENT => {
                matches!(self, Self::General | Self::Transfer | Self::ValidatorClaim)
            }
            ACCOUNT_WITHDRAW_IDENT | ACCOUNT_LOCK_FEE_AND_WITHDRAW_IDENT => {
                self != Self::AccountDepositSettingsUpdate
            }
            _ if DEPOSITS.contains(&method) => self != Self::AccountDepositSettingsUpdate,
            _ => self.does(Step::Method(Receiver::Account, method)),
        }
    }

    /// Whether this is what the class is for: a manifest of it has at least one.
    fn does(self, step: Step<'_>) -> bool {
        let Step::Method(receiver, method) = step else {
            return false;
        };
        match self {
            Self::ValidatorStake => {
                receiver == Receiver::Validator && method == VALIDATOR_STAKE_IDENT
            }
            Self::ValidatorUnstake => {
                receiver == Receiver::Validator && method == VALIDATOR_UNSTAKE_IDENT
            }
            Self::ValidatorClaim => {
                receiver == Receiver::Validator && method == VALIDATOR_CLAIM_XRD_IDENT
            }
            // The three kinds of pool give their methods the same names.
            Self::PoolContribution => {
                receiver == Receiver::Pool && method == ONE_RESOURCE_POOL_CONTRIBUTE_IDENT
            }
            Self::PoolRedemption => {
                receiver == Receiver::Pool && method == ONE_RESOURCE_POOL_REDEEM_IDENT
            }
            Self::AccountDepositSettingsUpdate => {
                receiver == Receiver::Account && SETTINGS.contains(&method)
            }
            Self::Transfer | Self::General => false,
        }
    }

    /// Whether the class asks for no more than its instructions being there.
    fn required(self, did: bool, moved: &Movements) -> bool {
        let both_ways = !moved.from.is_empty() && !moved.to.is_empty();
        let only = |kind: fn(&Withdrawn) -> bool| {
            did && both_ways
                && moved.withdrawn.iter().all(kind)
                && moved.to.is_subset(&moved.from)
                && !moved
                    .withdrawn
                    .iter()
                    .any(|w| moved.deposited.contains(&w.resource))
        };
        match self {
            Self::General => true,
            Self::Transfer => both_ways,
            Self::AccountDepositSettingsUpdate => did,
            Self::ValidatorStake => only(|w| w.resource == ManifestResourceAddress::Static(XRD)),
            Self::ValidatorUnstake | Self::PoolContribution | Self::PoolRedemption => {
                only(|w| w.fungible == Some(true))
            }
            Self::ValidatorClaim => only(|w| w.fungible == Some(false)),
        }
    }
}

/// A manifest's classes, the most specific first; none when its static analysis fails.
fn classes_of(manifest: &impl ReadableManifest) -> Vec<ManifestClass> {
    // Only a subintent's worktop may hold anything at the start.
    let mut visitor = StaticResourceMovementsVisitor::new(false);
    let interpreter =
        StaticManifestInterpreter::new(ValidationRuleset::babylon_equivalent(), manifest);
    if interpreter
        .validate_and_apply_visitor(&mut visitor)
        .is_err()
    {
        return Vec::new();
    }
    let analysis = visitor.output();
    let instructions: Vec<AnyInstruction> = manifest.iter_cloned_instructions().collect();
    if instructions.is_empty() {
        return Vec::new();
    }
    let named = named_blueprints(&instructions);
    let steps: Vec<Step<'_>> = instructions.iter().map(|i| step(i, &named)).collect();
    let Some(moved) = movements(&instructions, &named, &analysis) else {
        return Vec::new();
    };
    CLASSES
        .iter()
        .copied()
        .filter(|class| {
            let did = steps.iter().any(|&step| class.does(step));
            steps.iter().all(|&step| class.permits(step)) && class.required(did, &moved)
        })
        .collect()
}

/// The classes of a user transaction's manifest (its root intent's, in a V2 one).
pub fn manifest_classes(transaction: &UserTransaction) -> Vec<ManifestClass> {
    match transaction {
        UserTransaction::V1(transaction) => classes_of(&TransactionManifestV1::from_intent(
            &transaction.signed_intent.intent,
        )),
        UserTransaction::V2(transaction) => classes_of(&TransactionManifestV2::from_intent_core(
            &transaction
                .signed_transaction_intent
                .transaction_intent
                .root_intent_core,
        )),
    }
}

#[cfg(test)]
#[path = "classes_tests.rs"]
mod tests;
