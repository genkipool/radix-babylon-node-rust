//! The request types of the transaction routes.

use super::*;
use crate::newtonsoft::Family;

const FLAGS: Class = Class {
    name: "PreviewFlags",
    creator: true,
    fields: &[
        field("use_free_credit", Ty::Bool),
        field("assume_all_signature_proofs", Ty::Bool),
        field("skip_epoch_check", Ty::Bool),
        field("disable_auth_checks", Ty::Bool),
    ],
};
const PREVIEW_OPT_INS: Class = Class {
    name: "TransactionPreviewOptIns",
    creator: true,
    fields: &[field("radix_engine_toolkit_receipt", Ty::Bool)],
};
const PREVIEW_V2_OPT_INS: Class = Class {
    name: "TransactionPreviewV2OptIns",
    creator: true,
    fields: &[
        field("core_api_receipt", Ty::Bool),
        field("radix_engine_toolkit_receipt", Ty::Bool),
        field("logs", Ty::Bool),
    ],
};

static KEY_TYPES: Names = Names {
    name: "PublicKeyType",
    values: &[("EcdsaSecp256k1", 1), ("EddsaEd25519", 2)],
};
const KEY_TYPE: Field = required("key_type", Ty::Enum(&KEY_TYPES));
static PUBLIC_KEY: Family = Family {
    key: "key_type",
    base: &Class {
        name: "PublicKey",
        creator: false,
        fields: &[KEY_TYPE],
    },
    subtypes: &[
        (
            "EcdsaSecp256k1",
            Class {
                name: "PublicKeyEcdsaSecp256k1",
                creator: false,
                fields: &[required("key_hex", STR), KEY_TYPE],
            },
        ),
        (
            "EddsaEd25519",
            Class {
                name: "PublicKeyEddsaEd25519",
                creator: false,
                fields: &[required("key_hex", STR), KEY_TYPE],
            },
        ),
    ],
};

const KEY: Ty = Ty::Sub(&PUBLIC_KEY);

static PREVIEW_TYPES: Names = Names {
    name: "PreviewTransactionType",
    values: &[("Compiled", 1)],
};
const PREVIEW_TYPE: Field = required("type", Ty::Enum(&PREVIEW_TYPES));
static PREVIEW_TRANSACTION: Family = Family {
    key: "type",
    base: &Class {
        name: "PreviewTransaction",
        creator: false,
        fields: &[PREVIEW_TYPE],
    },
    subtypes: &[(
        "Compiled",
        Class {
            name: "CompiledPreviewTransaction",
            creator: false,
            fields: &[required("preview_transaction_hex", STR), PREVIEW_TYPE],
        },
    )],
};

/// `InclusiveBetween(0, 10000000000)` on an epoch.
const LAST_EPOCH: i64 = 10_000_000_000;

request!(
    /// `/transaction/preview`.
    TransactionPreviewRequest,
    &[
        field("opt_ins", Ty::Obj(&PREVIEW_OPT_INS)),
        required("manifest", STR),
        field("blobs_hex", STRINGS),
        field("start_epoch_inclusive", Ty::Long),
        field("end_epoch_exclusive", Ty::Long),
        field("notary_public_key", KEY),
        field("notary_is_signatory", Ty::Bool),
        field("tip_percentage", Ty::Int),
        field("nonce", Ty::Long),
        field("signer_public_keys", Ty::List(&KEY)),
        field("message", Ty::Json),
        field("flags", Ty::Obj(&FLAGS)),
    ],
    |r, _cx, f| {
        let number = |name: &str| r.get(name).and_then(Value::as_i64).unwrap_or(0);
        f.not_empty(r, "manifest", "Manifest", "Manifest");
        f.hex_items(r, "blobs_hex", "BlobsHex", "Blobs Hex");
        f.between(
            number("start_epoch_inclusive"),
            LAST_EPOCH,
            ("StartEpochInclusive", "Start Epoch Inclusive"),
        );
        f.between(
            number("end_epoch_exclusive"),
            LAST_EPOCH,
            ("EndEpochExclusive", "End Epoch Exclusive"),
        );
        f.public_key("NotaryPublicKey", r.get("notary_public_key"));
        f.between(
            number("tip_percentage"),
            255,
            ("TipPercentage", "Tip Percentage"),
        );
        f.nonce(number("nonce"));
        f.not_null(
            r,
            "signer_public_keys",
            "SignerPublicKeys",
            "Signer Public Keys",
        );
        let signers = r.get("signer_public_keys").and_then(Value::as_array);
        for (i, key) in signers.into_iter().flatten().enumerate() {
            f.public_key(&format!("SignerPublicKeys[{i}]"), Some(key));
        }
        f.not_null(r, "flags", "Flags", "Flags");
    }
);

request!(
    /// `/transaction/preview-v2`.
    TransactionPreviewV2Request,
    &[
        required("preview_transaction", Ty::Sub(&PREVIEW_TRANSACTION)),
        field("flags", Ty::Obj(&FLAGS)),
        field("opt_ins", Ty::Obj(&PREVIEW_V2_OPT_INS)),
    ],
    |r, _cx, f| {
        f.not_null(
            r,
            "preview_transaction",
            "PreviewTransaction",
            "Preview Transaction",
        );
        f.preview_transaction(r.get("preview_transaction"));
        f.not_null(r, "flags", "Flags", "Flags");
    }
);

request!(
    /// `/transaction/submit`.
    TransactionSubmitRequest,
    &[required("notarized_transaction_hex", STR)],
    |r, _cx, f| {
        f.hex_text(
            r,
            "notarized_transaction_hex",
            "NotarizedTransactionHex",
            "Notarized Transaction Hex",
        );
    }
);

request!(
    /// `/transaction/status`.
    TransactionStatusRequest,
    &[required("intent_hash", STR)],
    |r, cx, f| {
        f.not_null(r, "intent_hash", "IntentHash", "Intent Hash");
        f.address_only(r, "intent_hash", "IntentHash", cx);
    }
);

request!(
    /// `/transaction/subintent-status`.
    TransactionSubintentStatusRequest,
    &[required("subintent_hash", STR)],
    |r, cx, f| {
        f.not_null(r, "subintent_hash", "SubintentHash", "Subintent Hash");
        f.address_only(r, "subintent_hash", "SubintentHash", cx);
    }
);

pub(super) const DETAILS_OPT_INS: Class = Class {
    name: "TransactionDetailsOptIns",
    creator: true,
    fields: &[
        field("raw_hex", Ty::Bool),
        field("receipt_state_changes", Ty::Bool),
        field("receipt_fee_summary", Ty::Bool),
        field("receipt_fee_source", Ty::Bool),
        field("receipt_fee_destination", Ty::Bool),
        field("receipt_costing_parameters", Ty::Bool),
        field("receipt_events", Ty::Bool),
        field("detailed_events", Ty::Bool),
        field("receipt_output", Ty::Bool),
        field("affected_global_entities", Ty::Bool),
        field("manifest_instructions", Ty::Bool),
        field("balance_changes", Ty::Bool),
    ],
};

request!(
    /// `/transaction/committed-details`.
    TransactionCommittedDetailsRequest,
    &[
        AT,
        required("intent_hash", STR),
        field("opt_ins", Ty::Obj(&DETAILS_OPT_INS)),
    ],
    |r, cx, f| {
        f.not_null(r, "intent_hash", "IntentHash", "Intent Hash");
        f.address_only(r, "intent_hash", "IntentHash", cx);
        f.ledger_state(r, cx);
    }
);

static BADGE_TYPES: Names = Names {
    name: "AccountAuthorizedDepositorBadgeType",
    values: &[("ResourceBadge", 1), ("NonFungibleBadge", 2)],
};
const BADGE_TYPE: Field = required("badge_type", Ty::Enum(&BADGE_TYPES));
const RESOURCE_BADGE: Class = Class {
    name: "AccountDepositPreValidationResourceBadge",
    creator: false,
    fields: &[required("resource_address", STR), BADGE_TYPE],
};
const NON_FUNGIBLE_BADGE: Class = Class {
    name: "AccountDepositPreValidationNonFungibleBadge",
    creator: false,
    fields: &[
        required("resource_address", STR),
        required("non_fungible_id", STR),
        BADGE_TYPE,
    ],
};
static BADGE: Family = Family {
    key: "badge_type",
    base: &Class {
        name: "TransactionAccountDepositPreValidationAuthorizedDepositorBadge",
        creator: false,
        fields: &[BADGE_TYPE],
    },
    subtypes: &[
        (RESOURCE_BADGE.name, RESOURCE_BADGE),
        (NON_FUNGIBLE_BADGE.name, NON_FUNGIBLE_BADGE),
        ("ResourceBadge", RESOURCE_BADGE),
        ("NonFungibleBadge", NON_FUNGIBLE_BADGE),
    ],
};

request!(
    /// `/transaction/account-deposit-pre-validation`.
    AccountDepositPreValidationRequest,
    &[
        required("account_address", STR),
        required("resource_addresses", STRINGS),
        field("badge", Ty::Sub(&BADGE)),
    ],
    |r, cx, f| {
        account(r, cx, f);
        let words = "Resource Addresses";
        f.list(
            r,
            ("resource_addresses", "ResourceAddresses", words),
            MAX_DEPOSIT_RESOURCES,
            |f, path, address| f.address_item((path, words), address, cx),
        );
        f.deposit_badge(r.get("badge"), cx);
    }
);
