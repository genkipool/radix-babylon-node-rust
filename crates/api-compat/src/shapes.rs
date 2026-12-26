//! The Gateway's request types (C# 1.10.7), as [`crate::newtonsoft`] reads them and
//! [`crate::validation`] checks them: a body is first read with Newtonsoft's conversions, and only
//! a body read without error has the route's FluentValidation rules run on it. Either step's
//! failures come back as the Gateway lists them (ModelState keys and messages, in its order).

use crate::newtonsoft::{self, Class, Field, ModelErrors, Names, Ty};
use crate::validation::{
    Context, Failures, MAX_DEPOSIT_RESOURCES, MAX_DETAILS_ADDRESSES, MAX_PAGE_SIZE,
    MAX_ROLE_REQUIREMENTS, MAX_UPTIME_VALIDATORS,
};
use serde_json::Value;

/// A route's request: its model class and its validator.
pub(crate) trait Shape {
    const CLASS: &'static Class;
    fn validate(request: &Value, cx: &Context<'_>, f: &mut Failures);
}

/// The body read as `T` and validated: the model as JSON (canonical names, converted values).
///
/// # Errors
/// The ModelState keys and errors the Gateway answers 400 with.
pub(crate) fn read<T: Shape>(body: &[u8], cx: &Context<'_>) -> Result<Value, ModelErrors> {
    let request = newtonsoft::bind(body, T::CLASS).map_err(newtonsoft::model_state_order)?;
    let mut failures = Failures::default();
    T::validate(&request, cx, &mut failures);
    if failures.0.is_empty() {
        Ok(request)
    } else {
        Err(newtonsoft::model_state_order(failures.0))
    }
}

pub(crate) const fn field(name: &'static str, ty: Ty) -> Field {
    Field {
        name,
        ty,
        required: false,
    }
}

const fn required(name: &'static str, ty: Ty) -> Field {
    let mut field = field(name, ty);
    field.required = true;
    field
}

/// Whether a request's class is built by its constructor with parameters: the SDK's generator adds
/// a `[JsonConstructor]` without them only to a class with a required property.
const fn none_required(mut fields: &[Field]) -> bool {
    while let Some((first, rest)) = fields.split_first() {
        if first.required {
            return false;
        }
        fields = rest;
    }
    true
}

const STR: Ty = Ty::Str;
const STRINGS: Ty = Ty::List(&Ty::Str);

const LEDGER_STATE: Class = Class {
    name: "LedgerStateSelector",
    creator: true,
    fields: &[
        field("state_version", Ty::Int64),
        field("timestamp", Ty::Date),
        field("epoch", Ty::Int64),
        field("round", Ty::Int64),
    ],
};
const AT: Field = field("at_ledger_state", Ty::Obj(&LEDGER_STATE));
const CURSOR: Field = field("cursor", STR);
const LIMIT: Field = field("limit_per_page", Ty::Int32);
static LEVELS: Names = Names {
    name: "ResourceAggregationLevel",
    values: &[("Global", 1), ("Vault", 2)],
};
const LEVEL: Field = field("aggregation_level", Ty::Choice(&LEVELS));

const FUNGIBLES_OPT_INS: Class = Class {
    name: "StateEntityFungiblesPageRequestOptIns",
    creator: true,
    fields: &[field("explicit_metadata", STRINGS)],
};
const DETAILS_OPT_INS: Class = Class {
    name: "StateEntityDetailsOptIns",
    creator: true,
    fields: &[
        field("ancestor_identities", Ty::Bool),
        field("component_royalty_config", Ty::Bool),
        field("component_royalty_vault_balance", Ty::Bool),
        field("package_royalty_vault_balance", Ty::Bool),
        field("non_fungible_include_nfids", Ty::Bool),
        field("explicit_metadata", STRINGS),
        field("dapp_two_way_links", Ty::Bool),
        field("native_resource_details", Ty::Bool),
    ],
};
const KEY_ITEM: Class = Class {
    name: "StateKeyValueStoreDataRequestKeyItem",
    creator: true,
    fields: &[field("key_hex", STR), field("key_json", Ty::Sbor)],
};

const ACCOUNT_LOCKER_ADDRESS: Class = Class {
    name: "AccountLockerAddress",
    creator: false,
    fields: &[
        required("locker_address", STR),
        required("account_address", STR),
    ],
};

/// Address fields: their JSON name, property path and display name.
type AddressField = (&'static str, &'static str, &'static str);
const ADDRESS: AddressField = ("address", "Address", "Address");
const RESOURCE: AddressField = ("resource_address", "ResourceAddress", "Resource Address");
const PACKAGE: AddressField = ("package_address", "PackageAddress", "Package Address");
const VAULT: AddressField = ("vault_address", "VaultAddress", "Vault Address");
const KV_STORE: AddressField = (
    "key_value_store_address",
    "KeyValueStoreAddress",
    "Key Value Store Address",
);

/// Cursor, paging and page size, in the order the page validators run them.
fn paging(request: &Value, f: &mut Failures) {
    f.cursor(request);
    f.paginable(request);
    f.limit(request);
}

/// The checks both routes that page an entity's resources start with; they run the rest in
/// different orders.
fn resources_start(request: &Value, cx: &Context<'_>, f: &mut Failures) {
    f.address(request, ADDRESS, cx);
    f.level(request);
    f.ledger_state(request, cx);
}

/// The checks of both routes that page one resource's vaults in an entity.
fn resource_vaults(request: &Value, cx: &Context<'_>, f: &mut Failures) {
    f.address(request, ADDRESS, cx);
    f.address(request, RESOURCE, cx);
    f.ledger_state(request, cx);
    paging(request, f);
}

/// A route's request type: the struct naming it, its class and its validator.
macro_rules! request {
    ($(#[$doc:meta])* $name:ident, $fields:expr, |$r:ident, $cx:ident, $f:ident| $body:block) => {
        $(#[$doc])*
        #[derive(Debug)]
        pub(crate) struct $name;

        impl Shape for $name {
            const CLASS: &'static Class = &Class {
                name: stringify!($name),
                creator: none_required($fields),
                fields: $fields,
            };
            fn validate($r: &Value, $cx: &Context<'_>, $f: &mut Failures) $body
        }
    };
}

mod extensions;
mod non_fungibles;
mod stream;
#[cfg(test)]
mod tests;
mod transactions;
mod validators;
pub(crate) use extensions::{
    EntitiesByRoleRequirementLookupRequest, EntitiesByRoleRequirementPageRequest,
    ImplicitRequirementsLookupRequest, ResourceHoldersRequest,
};
pub(crate) use non_fungibles::{
    StateEntityNonFungibleIdsPageRequest, StateEntityNonFungibleResourceVaultsPageRequest,
    StateEntityNonFungiblesPageRequest, StateNonFungibleDataRequest, StateNonFungibleIdsRequest,
    StateNonFungibleLocationRequest,
};
pub(crate) use stream::StreamTransactionsRequest;
pub(crate) use transactions::{
    AccountDepositPreValidationRequest, TransactionCommittedDetailsRequest,
    TransactionPreviewRequest, TransactionPreviewV2Request, TransactionStatusRequest,
    TransactionSubintentStatusRequest, TransactionSubmitRequest,
};
pub(crate) use validators::{StateValidatorsListRequest, ValidatorsUptimeRequest};

request!(
    /// `/state/entity/page/fungibles`.
    StateEntityFungiblesPageRequest,
    &[
        LEVEL,
        AT,
        CURSOR,
        LIMIT,
        required("address", STR),
        field("opt_ins", Ty::Obj(&FUNGIBLES_OPT_INS)),
    ],
    |r, cx, f| {
        resources_start(r, cx, f);
        paging(r, f);
        f.explicit_metadata(r);
    }
);

request!(
    /// `/state/entity/page/fungible-vaults`.
    StateEntityFungibleResourceVaultsPageRequest,
    &[
        AT,
        CURSOR,
        LIMIT,
        required("address", STR),
        required("resource_address", STR)
    ],
    |r, cx, f| {
        resource_vaults(r, cx, f);
    }
);

request!(
    /// `/state/key-value-store/keys`.
    StateKeyValueStoreKeysRequest,
    &[AT, CURSOR, LIMIT, required("key_value_store_address", STR)],
    |r, cx, f| {
        f.address(r, KV_STORE, cx);
        f.ledger_state(r, cx);
        paging(r, f);
    }
);

request!(
    /// `/state/key-value-store/data`.
    StateKeyValueStoreDataRequest,
    &[
        AT,
        required("key_value_store_address", STR),
        required("keys", Ty::List(&Ty::Obj(&KEY_ITEM))),
    ],
    |r, cx, f| {
        f.address(r, KV_STORE, cx);
        f.list(
            r,
            ("keys", "Keys", "Keys"),
            MAX_PAGE_SIZE,
            Failures::key_item,
        );
        f.ledger_state(r, cx);
    }
);

request!(
    /// `/state/entity/page/metadata`.
    StateEntityMetadataPageRequest,
    &[AT, CURSOR, LIMIT, required("address", STR)],
    |r, cx, f| {
        f.address(r, ADDRESS, cx);
        f.ledger_state(r, cx);
        paging(r, f);
    }
);

request!(
    /// `/state/entity/details`. Its validator has no rule on `aggregation_level`.
    StateEntityDetailsRequest,
    &[
        LEVEL,
        AT,
        field("opt_ins", Ty::Obj(&DETAILS_OPT_INS)),
        required("addresses", STRINGS),
    ],
    |r, cx, f| {
        f.ledger_state(r, cx);
        f.list(
            r,
            ("addresses", "Addresses", "Addresses"),
            MAX_DETAILS_ADDRESSES,
            |f, path, address| f.address_item((path, "Addresses"), address, cx),
        );
        f.explicit_metadata(r);
    }
);

/// The rules of a request's account: `RadixAddressValidator`, and not null, which the Gateway's
/// validators leave out (it answers a null one with a 500: docs/OFFICIAL-ISSUES.md, G2).
fn account(r: &Value, cx: &Context<'_>, f: &mut Failures) {
    f.not_null(r, "account_address", "AccountAddress", "Account Address");
    f.address_only(r, "account_address", "AccountAddress", cx);
}

/// The account rule pages' rules.
fn account_page(r: &Value, cx: &Context<'_>, f: &mut Failures) {
    f.ledger_state(r, cx);
    paging(r, f);
    account(r, cx, f);
}

/// The rules of a page of what is heavy (blueprints, codes, schemas) of the entity `field` names.
fn heavy_page(r: &Value, field: AddressField, cx: &Context<'_>, f: &mut Failures) {
    f.address(r, field, cx);
    f.ledger_state(r, cx);
    f.cursor(r);
    f.limit(r);
    f.paginable(r);
}

request!(
    /// `/state/package/page/blueprints` (`StatePackageBlueprintPageRequestValidator`: the
    /// address, the ledger state, the cursor, the limit, then the paging rules).
    StatePackageBlueprintPageRequest,
    &[AT, CURSOR, LIMIT, required("package_address", STR)],
    |r, cx, f| {
        heavy_page(r, PACKAGE, cx, f);
    }
);

request!(
    /// `/state/package/page/codes` (`StatePackageCodePageRequestValidator`, the same).
    StatePackageCodePageRequest,
    &[AT, CURSOR, LIMIT, required("package_address", STR)],
    |r, cx, f| {
        heavy_page(r, PACKAGE, cx, f);
    }
);

request!(
    /// `/state/entity/page/schemas` (`StateEntitySchemaPageRequestValidator`, the same of any
    /// entity).
    StateEntitySchemaPageRequest,
    &[AT, CURSOR, LIMIT, required("address", STR)],
    |r, cx, f| {
        heavy_page(r, ADDRESS, cx, f);
    }
);

request!(
    /// `/state/account/page/resource-preferences`.
    StateAccountResourcePreferencesPageRequest,
    &[AT, CURSOR, LIMIT, required("account_address", STR)],
    |r, cx, f| {
        account_page(r, cx, f);
    }
);

request!(
    /// `/state/account/page/authorized-depositors`.
    StateAccountAuthorizedDepositorsPageRequest,
    &[AT, CURSOR, LIMIT, required("account_address", STR)],
    |r, cx, f| {
        account_page(r, cx, f);
    }
);

request!(
    /// `/state/account-locker/page/vaults`.
    StateAccountLockerPageVaultsRequest,
    &[
        AT,
        CURSOR,
        LIMIT,
        required("locker_address", STR),
        required("account_address", STR)
    ],
    |r, cx, f| {
        f.address(r, ("locker_address", "LockerAddress", "Locker Address"), cx);
        f.address(
            r,
            ("account_address", "AccountAddress", "Account Address"),
            cx,
        );
        f.ledger_state(r, cx);
        paging(r, f);
    }
);

request!(
    /// `/state/account-lockers/touched-at`.
    StateAccountLockersTouchedAtRequest,
    &[
        AT,
        required(
            "account_lockers",
            Ty::List(&Ty::Obj(&ACCOUNT_LOCKER_ADDRESS))
        )
    ],
    |r, cx, f| {
        f.list(
            r,
            ("account_lockers", "AccountLockers", "Account Lockers"),
            MAX_PAGE_SIZE,
            |f, path, item| f.locker_pair(path, item, cx),
        );
        f.ledger_state(r, cx);
    }
);
