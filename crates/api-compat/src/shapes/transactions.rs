//! The request types of the transaction previews and of the submission.

use super::*;
use crate::newtonsoft::{Family, Names};

const fn flag(name: &'static str) -> Field {
    field(name, Ty::Bool)
}

const FLAGS: Class = Class {
    name: "PreviewFlags",
    creator: true,
    fields: &[
        flag("use_free_credit"),
        flag("assume_all_signature_proofs"),
        flag("skip_epoch_check"),
        flag("disable_auth_checks"),
    ],
};
const PREVIEW_OPT_INS: Class = Class {
    name: "TransactionPreviewOptIns",
    creator: true,
    fields: &[flag("radix_engine_toolkit_receipt")],
};
const PREVIEW_V2_OPT_INS: Class = Class {
    name: "TransactionPreviewV2OptIns",
    creator: true,
    fields: &[
        flag("core_api_receipt"),
        flag("radix_engine_toolkit_receipt"),
        flag("logs"),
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
