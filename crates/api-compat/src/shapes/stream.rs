//! The request type of `/stream/transactions`.

use super::*;

static KINDS: Names = Names {
    name: "StreamTransactionsRequest+KindFilterEnum",
    values: &[("User", 1), ("EpochChange", 2), ("All", 3)],
};
static STATUSES: Names = Names {
    name: "StreamTransactionsRequest+TransactionStatusFilterEnum",
    values: &[("Success", 1), ("Failure", 2), ("All", 3)],
};
static ORDERS: Names = Names {
    name: "StreamTransactionsRequest+OrderEnum",
    values: &[("Asc", 1), ("Desc", 2)],
};
static EVENTS: Names = Names {
    name: "StreamTransactionsRequestEventFilterItem+EventEnum",
    values: &[("Deposit", 1), ("Withdrawal", 2)],
};
static MANIFEST_CLASSES: Names = Names {
    name: "ManifestClass",
    values: &[
        ("General", 1),
        ("Transfer", 2),
        ("PoolContribution", 3),
        ("PoolRedemption", 4),
        ("ValidatorStake", 5),
        ("ValidatorUnstake", 6),
        ("ValidatorClaim", 7),
        ("AccountDepositSettingsUpdate", 8),
    ],
};
const EVENT_FILTER: Class = Class {
    name: "StreamTransactionsRequestEventFilterItem",
    creator: false,
    fields: &[
        required("event", Ty::Enum(&EVENTS)),
        field("emitter_address", STR),
        field("resource_address", STR),
    ],
};
const EVENT_FILTER_ITEM: Ty = Ty::Obj(&EVENT_FILTER);
const MANIFEST_CLASS_FILTER: Class = Class {
    name: "StreamTransactionsRequestAllOfManifestClassFilter",
    creator: false,
    fields: &[
        required("class", Ty::Enum(&MANIFEST_CLASSES)),
        field("match_only_most_specific", Ty::Bool),
    ],
};

/// The lists of addresses the Gateway checks, in the order it checks them: their JSON name,
/// property path and display name.
const ADDRESS_FILTERS: [AddressField; 8] = [
    (
        "manifest_accounts_withdrawn_from_filter",
        "ManifestAccountsWithdrawnFromFilter",
        "Manifest Accounts Withdrawn From Filter",
    ),
    (
        "manifest_accounts_deposited_into_filter",
        "ManifestAccountsDepositedIntoFilter",
        "Manifest Accounts Deposited Into Filter",
    ),
    (
        "affected_global_entities_filter",
        "AffectedGlobalEntitiesFilter",
        "Affected Global Entities Filter",
    ),
    (
        "event_global_emitters_filter",
        "EventGlobalEmittersFilter",
        "Event Global Emitters Filter",
    ),
    (
        "manifest_badges_presented_filter",
        "ManifestBadgesPresentedFilter",
        "Manifest Badges Presented Filter",
    ),
    (
        "manifest_resources_filter",
        "ManifestResourcesFilter",
        "Manifest Resources Filter",
    ),
    (
        "accounts_with_manifest_owner_method_calls",
        "AccountsWithManifestOwnerMethodCalls",
        "Accounts With Manifest Owner Method Calls",
    ),
    (
        "accounts_without_manifest_owner_method_calls",
        "AccountsWithoutManifestOwnerMethodCalls",
        "Accounts Without Manifest Owner Method Calls",
    ),
];

request!(
    /// `/stream/transactions`.
    ///
    /// The Gateway neither checks nor counts `transaction_status_filter` and
    /// `balance_change_resources_filter`.
    StreamTransactionsRequest,
    &[
        AT,
        field("from_ledger_state", Ty::Obj(&LEDGER_STATE)),
        CURSOR,
        LIMIT,
        field("kind_filter", Ty::Choice(&KINDS)),
        field("manifest_accounts_withdrawn_from_filter", STRINGS),
        field("manifest_accounts_deposited_into_filter", STRINGS),
        field("manifest_badges_presented_filter", STRINGS),
        field("manifest_resources_filter", STRINGS),
        field("affected_global_entities_filter", STRINGS),
        field("events_filter", Ty::List(&EVENT_FILTER_ITEM)),
        field("accounts_with_manifest_owner_method_calls", STRINGS),
        field("accounts_without_manifest_owner_method_calls", STRINGS),
        field("manifest_class_filter", Ty::Obj(&MANIFEST_CLASS_FILTER)),
        field("event_global_emitters_filter", STRINGS),
        field("balance_change_resources_filter", STRINGS),
        field("transaction_status_filter", Ty::Choice(&STATUSES)),
        field("order", Ty::Choice(&ORDERS)),
        field("opt_ins", Ty::Obj(&transactions::DETAILS_OPT_INS)),
    ],
    |r, cx, f| {
        let given = |name: &str| r.get(name).filter(|v| !v.is_null());
        let items = |name: &str| r.get(name).and_then(Value::as_array).into_iter().flatten();
        f.ledger_state(r, cx);
        f.cursor(r);
        f.limit(r);
        f.selector(r.get("from_ledger_state"), "FromLedgerState", cx);
        if let Some(kind) = given("kind_filter").and_then(Value::as_i64) {
            f.in_enum(kind, 3, ("KindFilter", "Kind Filter"));
        }
        if let Some(order) = given("order").and_then(Value::as_i64) {
            f.in_enum(order, 2, ("Order", "Order"));
        }
        let mut filters = 0;
        for (name, path, words) in ADDRESS_FILTERS {
            for (i, address) in items(name).enumerate() {
                f.address_item((&format!("{path}[{i}]"), words), address, cx);
                filters += 1;
            }
        }
        if let Some(class) = given("manifest_class_filter") {
            f.named(class, "class", ("ManifestClassFilter.Class", "Class"));
            filters += 1;
        }
        for (i, filter) in items("events_filter").enumerate() {
            f.event_filter(&format!("EventsFilter[{i}]"), filter, cx);
            filters += 1;
        }
        filters += usize::from(given("kind_filter").is_some());
        f.filter_count(filters);
    }
);
