//! What a manifest moves out of accounts and into them.

use super::*;

/// A resource an account is asked for.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Withdrawn {
    pub(super) resource: ManifestResourceAddress,
    /// `None` when the address is of no resource the manifest tells the kind of.
    pub(super) fungible: Option<bool>,
}

/// What a manifest moves out of accounts and into them.
#[derive(Debug, Default)]
pub(super) struct Movements {
    /// The accounts withdrawn from and deposited to, as the manifest writes their addresses.
    pub(super) from: BTreeSet<ManifestGlobalAddress>,
    pub(super) to: BTreeSet<ManifestGlobalAddress>,
    pub(super) withdrawn: Vec<Withdrawn>,
    /// The resources known to be in the deposits.
    pub(super) deposited: Vec<ManifestResourceAddress>,
}

/// Reads what accounts are asked for and given; `None` when a call to an account does not read
/// (the static analysis refuses those before).
pub(super) fn movements(
    instructions: &[AnyInstruction],
    named: &Named,
    analysis: &StaticResourceMovementsOutput,
) -> Option<Movements> {
    use AccountBlueprintMethod as M;
    let mut moved = Movements::default();
    for (at, instruction) in instructions.iter().enumerate() {
        let AnyInstruction::CallMethod(call) = instruction else {
            continue;
        };
        if !matches!(step(instruction, named), Step::Method(Receiver::Account, _)) {
            continue;
        }
        let resource = match account_method(call)? {
            M::Withdraw(input) => input.resource_address,
            M::LockFeeAndWithdraw(input) => input.resource_address,
            M::WithdrawNonFungibles(input) => input.resource_address,
            M::LockFeeAndWithdrawNonFungibles(input) => input.resource_address,
            M::Deposit(_)
            | M::DepositBatch(_)
            | M::TryDepositOrAbort(_)
            | M::TryDepositBatchOrAbort(_) => {
                moved.to.insert(call.address);
                moved.deposited.extend(known_resources(analysis, at));
                continue;
            }
            _ => continue,
        };
        moved.from.insert(call.address);
        moved.withdrawn.push(Withdrawn {
            resource,
            fungible: is_fungible(&resource, named),
        });
    }
    Some(moved)
}

/// The account's method a call is, with its arguments.
fn account_method(call: &CallMethod) -> Option<AccountBlueprintMethod> {
    // The receiver is an account already: any account's address reads the same.
    let account = ResolvedDynamicAddress::<GlobalAddress>::BlueprintResolvedFromNamedAddress(
        BlueprintId::new(&ACCOUNT_PACKAGE, ACCOUNT_BLUEPRINT),
        ManifestNamedAddress(0),
    );
    let invocation = TypedManifestNativeInvocation::from_method_invocation(
        &account,
        ModuleId::Main,
        &call.method_name,
        &call.args,
    );
    match invocation {
        Ok(Some(TypedManifestNativeInvocation::AccountBlueprintInvocation(
            AccountBlueprintInvocation::Method(method),
        ))) => Some(method),
        _ => None,
    }
}

fn is_fungible(resource: &ManifestResourceAddress, named: &Named) -> Option<bool> {
    match resource {
        ManifestResourceAddress::Static(resource) => Some(resource.is_fungible()),
        ManifestResourceAddress::Named(address) => {
            let blueprint = blueprint_of(named, *address)?;
            if blueprint.package_address != RESOURCE_PACKAGE {
                return None;
            }
            match blueprint.blueprint_name.as_str() {
                FUNGIBLE_RESOURCE_MANAGER_BLUEPRINT => Some(true),
                NON_FUNGIBLE_RESOURCE_MANAGER_BLUEPRINT => Some(false),
                _ => None,
            }
        }
    }
}

/// The resources the analysis knows something of among those given to the call at `at`.
fn known_resources(
    analysis: &StaticResourceMovementsOutput,
    at: usize,
) -> Vec<ManifestResourceAddress> {
    let Some(call) = analysis.invocation_static_information.get(&at) else {
        return Vec::new();
    };
    call.input
        .specified_resources()
        .iter()
        .filter(|(_, tracked)| {
            let bounds = tracked.bounds();
            let anything = bounds.lower_bound() == LowerBound::zero()
                && bounds.upper_bound() == UpperBound::unbounded();
            !bounds.is_zero() && !anything
        })
        .map(|(resource, _)| match resource {
            AnalyzerResourceAddress::Static(resource) => ManifestResourceAddress::Static(*resource),
            AnalyzerResourceAddress::Dynamic { named_address, .. } => {
                ManifestResourceAddress::Named(ManifestNamedAddress(*named_address))
            }
        })
        .collect()
}
