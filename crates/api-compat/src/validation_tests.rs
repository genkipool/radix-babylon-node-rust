use super::*;
use serde_json::json;

const MAINNET: Context<'static> = Context {
    hrp_suffix: "rdx",
    now_ms: 1_796_000_000_000,
};

const ACCOUNT: &str = "account_rdx128qs0ljtlph8tlzwhet4k48r7y8s6ycsp7s0n6lsxj4406v76wr8wt";

fn run(check: impl FnOnce(&mut Failures)) -> Vec<(String, String)> {
    let mut f = Failures::default();
    check(&mut f);
    f.0
}

fn one(path: &str, message: &str) -> Vec<(String, String)> {
    vec![(path.to_owned(), message.to_owned())]
}

#[test]
fn base64_is_checked_as_dotnet_checks_it() {
    for good in ["", "AAAA", "AA==", "A A=\n=", "ab+/"] {
        assert!(is_base64(good), "{good}");
    }
    for bad in ["00", "zz", "A===", "AA=A", "ab-_", "AAAÁ"] {
        assert!(!is_base64(bad), "{bad}");
    }
}

#[test]
fn addresses_are_bech32m_of_this_network() {
    let address = |v: serde_json::Value| {
        run(|f| {
            f.address(
                &json!({ "address": v }),
                ("address", "Address", "Address"),
                &MAINNET,
            )
        })
    };
    assert_eq!(address(json!(ACCOUNT)), vec![]);
    assert_eq!(
        address(json!(null)),
        one("Address", "'Address' must not be empty.")
    );
    assert_eq!(
        address(json!(" ")),
        vec![
            ("Address".into(), "'Address' must not be empty.".into()),
            (
                "Address".into(),
                "'Address' must be a valid Bech32M-encoded RadixAddress.".into()
            ),
        ]
    );
    let stokenet = "account_tdx_2_128qs0ljtlph8tlzwhet4k48r7y8s6ycsp7s0n6lsxj4406v76wr8wt";
    let other = run(|f| {
        f.address(
            &json!({ "address": stokenet }),
            ("address", "Address", "Address"),
            &MAINNET,
        )
    });
    // Not a valid checksum for its HRP: not Bech32m at all.
    assert_eq!(
        other,
        one(
            "Address",
            "'Address' must be a valid Bech32M-encoded RadixAddress."
        )
    );
    let stokenet = Context {
        hrp_suffix: "tdx_2_",
        ..MAINNET
    };
    assert_eq!(
        run(|f| f.address(
            &json!({ "address": ACCOUNT }),
            ("address", "Address", "Address"),
            &stokenet
        )),
        one(
            "Address",
            "'Address' doesn't belong to this network. Expected network Hrp suffix: tdx_2_"
        )
    );
    // The account rules' address has no NotEmpty: null passes, blank is only not Bech32m.
    assert_eq!(
        run(|f| f.address_only(&json!({}), "account_address", "AccountAddress", &MAINNET)),
        vec![]
    );
    assert_eq!(
        run(|f| f.address_only(
            &json!({"account_address": ""}),
            "account_address",
            "AccountAddress",
            &MAINNET
        )),
        one(
            "AccountAddress",
            "'AccountAddress' must be a valid Bech32M-encoded RadixAddress."
        )
    );
}

#[test]
fn the_ledger_state_selector_takes_one_kind_of_point() {
    let at =
        |s: serde_json::Value| run(|f| f.ledger_state(&json!({ "at_ledger_state": s }), &MAINNET));
    assert_eq!(at(json!({"state_version": 5})), vec![]);
    assert_eq!(at(json!({"epoch": 5, "round": 2})), vec![]);
    assert_eq!(
        at(json!({})),
        one(
            "AtLedgerState",
            "The property was not either (A) missing; (B) with only a State Version; (C) with \
             only a Timestamp; (D) with only an Epoch; or (E) with only an Epoch and Round"
        )
    );
    assert_eq!(
        at(json!({"state_version": 0})),
        one(
            "AtLedgerState.StateVersion",
            "'State Version' must be greater than '0'."
        )
    );
    assert_eq!(
        at(json!({"state_version": 2, "epoch": 3})),
        vec![
            (
                "AtLedgerState.Epoch".into(),
                "'Epoch' must be null when 'state_version' is defined.".into()
            ),
            (
                "AtLedgerState.StateVersion".into(),
                "'State Version' must be null when 'epoch' is defined.".into()
            ),
        ]
    );
    assert_eq!(
        at(json!({"round": 2})),
        vec![
            (
                "AtLedgerState".into(),
                "The property was not either (A) missing; (B) with only a State Version; (C) \
                 with only a Timestamp; (D) with only an Epoch; or (E) with only an Epoch and \
                 Round"
                    .into()
            ),
            (
                "AtLedgerState.Epoch".into(),
                "'Epoch' must not be null when 'round' is defined.".into()
            ),
        ]
    );
    assert_eq!(
        at(json!({"timestamp": "2099-01-01T00:00:00Z"})),
        one(
            "AtLedgerState.Timestamp",
            "'Timestamp' must not be in future."
        )
    );
    assert_eq!(at(json!({"timestamp": "2024-01-01"})), vec![]);
}

#[test]
fn paging_wants_a_version_with_any_cursor_and_a_positive_limit() {
    let paging = |r: serde_json::Value| {
        run(|f| {
            f.cursor(&r);
            f.paginable(&r);
            f.limit(&r);
        })
    };
    assert_eq!(
        paging(json!({"cursor": ""})),
        one(
            "AtLedgerState",
            "AtLedgerState.StateVersion is required if cursor is provided"
        )
    );
    assert_eq!(
        paging(json!({"cursor": "AAAA", "at_ledger_state": {"state_version": 1}})),
        vec![]
    );
    assert_eq!(
        paging(
            json!({"cursor": "zz", "at_ledger_state": {"state_version": 1}, "limit_per_page": 0})
        ),
        vec![
            (
                "Cursor".into(),
                "'Cursor' must be Base64-encoded value.".into()
            ),
            (
                "LimitPerPage".into(),
                "'Limit Per Page' must be greater than '0'.".into()
            ),
        ]
    );
}

#[test]
fn lists_are_counted_then_checked_item_by_item() {
    let ids = |v: serde_json::Value| {
        run(|f| {
            f.list(
                &json!({ "ids": v }),
                ("ids", "NonFungibleIds", "Non Fungible Ids"),
                2,
                |f, path, id| {
                    f.not_empty_item(path, "Non Fungible Ids", id);
                },
            );
        })
    };
    assert_eq!(
        ids(json!([])),
        one("NonFungibleIds", "'Non Fungible Ids' must not be empty.")
    );
    assert_eq!(
        ids(json!(["a", " ", "b"])),
        vec![
            (
                "NonFungibleIds.Count".into(),
                "'Non Fungible Ids Count' must be less than or equal to '2'.".into()
            ),
            (
                "NonFungibleIds[1]".into(),
                "'Non Fungible Ids' must not be empty.".into()
            ),
        ]
    );
    let key = |v: serde_json::Value| run(|f| f.key_item("Keys[0]", &v));
    assert_eq!(
        key(json!(null)),
        one("Keys[0]", "'Keys' must not be empty.")
    );
    assert_eq!(
        key(json!({})),
        one("Keys[0]", "Either key_hex or key_json must be not empty.")
    );
    assert_eq!(
        key(json!({"key_hex": "5c0"})),
        one("Keys[0].KeyHex", "'Key Hex' must be HEX-encoded value.")
    );
    assert_eq!(key(json!({"key_hex": ""})), vec![]);
}

#[test]
fn explicit_metadata_keys_are_at_most_20_of_at_most_100_characters() {
    let keys = |v: serde_json::Value| {
        run(|f| f.explicit_metadata(&json!({"opt_ins": {"explicit_metadata": v}})))
    };
    assert_eq!(keys(json!(["name"])), vec![]);
    assert_eq!(
        keys(json!(vec!["k"; 21])),
        one(
            "OptIns.ExplicitMetadata",
            "Maximum 20 explicit metadata properties are allowed."
        )
    );
    // Counted in UTF-16 units, as .NET counts a string's length.
    assert_eq!(
        keys(json!(["😀".repeat(51)])),
        one(
            "OptIns.ExplicitMetadata[0]",
            "The length of 'Explicit Metadata' must be 100 characters or fewer. You entered 102 \
             characters."
        )
    );
    assert_eq!(
        keys(json!([" "])),
        one(
            "OptIns.ExplicitMetadata[0]",
            "'Explicit Metadata' must not be empty."
        )
    );
}
