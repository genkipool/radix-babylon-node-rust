//! The non-fungible routes' request types.

use super::*;

const NON_FUNGIBLES_OPT_INS: Class = Class {
    name: "StateEntityNonFungiblesPageRequestOptIns",
    creator: true,
    fields: &[
        field("non_fungible_include_nfids", Ty::Bool),
        field("explicit_metadata", STRINGS),
    ],
};
const NF_VAULTS_OPT_INS: Class = Class {
    name: "StateEntityNonFungibleResourceVaultsPageOptIns",
    creator: true,
    fields: &[field("non_fungible_include_nfids", Ty::Bool)],
};

request!(
    /// `/state/entity/page/non-fungibles`.
    StateEntityNonFungiblesPageRequest,
    &[
        LEVEL,
        AT,
        CURSOR,
        LIMIT,
        required("address", STR),
        field("opt_ins", Ty::Obj(&NON_FUNGIBLES_OPT_INS)),
    ],
    |r, cx, f| {
        f.address(r, ADDRESS, cx);
        f.level(r);
        f.ledger_state(r, cx);
        f.cursor(r);
        f.explicit_metadata(r);
        f.paginable(r);
        f.limit(r);
    }
);

request!(
    /// `/state/entity/page/non-fungible-vaults`.
    StateEntityNonFungibleResourceVaultsPageRequest,
    &[
        AT,
        CURSOR,
        LIMIT,
        required("address", STR),
        required("resource_address", STR),
        field("opt_ins", Ty::Obj(&NF_VAULTS_OPT_INS)),
    ],
    |r, cx, f| {
        f.address(r, ADDRESS, cx);
        f.address(r, RESOURCE, cx);
        f.ledger_state(r, cx);
        paging(r, f);
    }
);

request!(
    /// `/state/entity/page/non-fungible-vault/ids`.
    StateEntityNonFungibleIdsPageRequest,
    &[
        AT,
        CURSOR,
        LIMIT,
        required("address", STR),
        required("vault_address", STR),
        required("resource_address", STR),
    ],
    |r, cx, f| {
        f.address(r, ADDRESS, cx);
        f.address(r, RESOURCE, cx);
        f.address(r, VAULT, cx);
        f.ledger_state(r, cx);
        paging(r, f);
    }
);

/// The location and data lookups' rules.
fn nf_lookup(r: &Value, cx: &Context<'_>, f: &mut Failures) {
    f.address(r, RESOURCE, cx);
    f.list(
        r,
        ("non_fungible_ids", "NonFungibleIds", "Non Fungible Ids"),
        MAX_PAGE_SIZE,
        |f, path, id| f.not_empty_item(path, "Non Fungible Ids", id),
    );
    f.ledger_state(r, cx);
}

request!(
    /// `/state/non-fungible/location`.
    StateNonFungibleLocationRequest,
    &[
        AT,
        required("resource_address", STR),
        required("non_fungible_ids", STRINGS)
    ],
    |r, cx, f| {
        nf_lookup(r, cx, f);
    }
);

request!(
    /// `/state/non-fungible/data`.
    StateNonFungibleDataRequest,
    &[
        AT,
        required("resource_address", STR),
        required("non_fungible_ids", STRINGS)
    ],
    |r, cx, f| {
        nf_lookup(r, cx, f);
    }
);

request!(
    /// `/state/non-fungible/ids`.
    StateNonFungibleIdsRequest,
    &[AT, CURSOR, LIMIT, required("resource_address", STR)],
    |r, cx, f| {
        f.address(r, RESOURCE, cx);
        f.ledger_state(r, cx);
        paging(r, f);
    }
);
