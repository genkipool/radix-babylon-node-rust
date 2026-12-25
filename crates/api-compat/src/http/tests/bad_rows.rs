//! A row that is not what the index writes is the index's fault: every route that reads it answers
//! 500, never a page that leaves it out or takes it for something else.

use radixd_index_store::{node_entry_key, parent_value};

use super::*;

type Row = (Table, Vec<u8>, Vec<u8>);

fn address(n: &NodeId) -> String {
    radix_common::address::AddressBech32Encoder::new(&NetworkDefinition::stokenet())
        .encode(n.as_bytes())
        .unwrap()
}

fn account() -> NodeId {
    node(EntityType::GlobalAccount, 1)
}

fn badge() -> NodeId {
    node(EntityType::GlobalNonFungibleResourceManager, 5)
}

fn nf_vault() -> NodeId {
    node(EntityType::InternalNonFungibleVault, 6)
}

fn id_key(n: u64) -> Vec<u8> {
    radix_common::data::scrypto::scrypto_encode(
        &radix_common::prelude::NonFungibleLocalId::integer(n),
    )
    .unwrap()
}

/// What each `(route, body)` answers over the [`index`] fixture with `rows` written at 51.
fn answers(rows: Vec<Row>, asked: Vec<(&'static str, Value)>) -> Vec<(u16, Value)> {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = index(dir.path());
    let mut batch = Batch::new(51, 51);
    for (table, key, value) in rows {
        batch.put(table, key, value);
    }
    store.commit(&batch).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    with_server(store, move |base| {
        for (route, body) in asked {
            tx.send(post_to(base, route, &body)).unwrap();
        }
    });
    rx.into_iter().collect()
}

/// Every one of `asked` answers 500 with `message` when `rows` are in the index, and does not
/// without them (so the rows are what it stumbles on).
fn stumbles(rows: Vec<Row>, asked: Vec<(&'static str, Value)>, message: &str) {
    let sound = answers(Vec::new(), asked.clone());
    let routes: Vec<_> = asked.iter().map(|(route, _)| *route).collect();
    let broken = answers(rows, asked);
    assert_eq!((sound.len(), broken.len()), (routes.len(), routes.len()));
    for ((route, sound), (status, body)) in routes.iter().zip(sound).zip(broken) {
        assert_ne!(sound.0, 500, "{route}: {}", sound.1);
        assert_eq!(status, 500, "{route}: {body}");
        let text = format!("Internal server error: {message}");
        assert_eq!(body["message"], text.as_str(), "{route}");
    }
}

const UNREAD: &str = "the index does not read";

#[test]
fn an_entity_s_creation() {
    let locker = node(EntityType::GlobalAccountLocker, 20);
    let package = node(EntityType::GlobalPackage, 21);
    let bad = |n: &NodeId| (Table::GlobalEntity, n.as_bytes().to_vec(), vec![1]);
    let (of_account, of_locker) = (address(&account()), address(&locker));
    stumbles(
        vec![bad(&account()), bad(&locker), bad(&package)],
        vec![
            (
                "/state/entity/page/metadata",
                json!({"address": of_account}),
            ),
            ("/state/entity/details", json!({"addresses": [of_account]})),
            (
                "/state/account/page/resource-preferences",
                json!({"account_address": of_account}),
            ),
            (
                "/state/package/page/blueprints",
                json!({"package_address": address(&package)}),
            ),
            (
                "/state/account-locker/page/vaults",
                json!({"locker_address": of_locker, "account_address": of_account}),
            ),
            (
                "/state/account-lockers/touched-at",
                json!({"account_lockers":
                       [{"locker_address": of_locker, "account_address": of_account}]}),
            ),
        ],
        UNREAD,
    );
}

#[test]
fn a_locker_s_entry_its_vaults_and_their_balances() {
    let locker = node(EntityType::GlobalAccountLocker, 20);
    let pair = node_entry_key(locker.as_bytes(), account().as_bytes());
    let vaults = (
        "/state/account-locker/page/vaults",
        json!({"locker_address": address(&locker), "account_address": address(&account())}),
    );
    let touched = (
        "/state/account-lockers/touched-at",
        json!({"account_lockers": [{"locker_address": address(&locker),
                                    "account_address": address(&account())}]}),
    );
    let created = (
        Table::GlobalEntity,
        locker.as_bytes().to_vec(),
        5u64.to_be_bytes().to_vec(),
    );
    let entry = |value| (Table::LockerEntry, pair.clone(), value);
    stumbles(
        vec![created.clone(), entry(vec![1])],
        vec![vaults.clone(), touched],
        UNREAD,
    );
    let defined = radixd_index_store::locker_entry_value(10, account().as_bytes());
    let a_vault = |vault: &NodeId| {
        (
            Table::LockerVault,
            radixd_index_store::locker_vault_key(&pair, 10, 0),
            radixd_index_store::locker_vault_value(badge().as_bytes(), vault.as_bytes()),
        )
    };
    let mut cut = a_vault(&nf_vault());
    cut.2.pop();
    stumbles(
        vec![created.clone(), entry(defined.clone()), cut],
        vec![vaults.clone()],
        UNREAD,
    );
    // Its balance now, or the one of then.
    let vault = node(EntityType::InternalFungibleVault, 30);
    let now = (Table::VaultBalance, vault.as_bytes().to_vec(), vec![1]);
    let then = (
        Table::VaultHistory,
        versioned_key(vault.as_bytes(), 10),
        vec![1],
    );
    for balance in [now, then] {
        stumbles(
            vec![
                created.clone(),
                entry(defined.clone()),
                a_vault(&vault),
                balance,
            ],
            vec![vaults.clone()],
            UNREAD,
        );
    }
    // A vault the index holds no balance for is not the index's fault: it cannot tell.
    let answer = answers(vec![created, entry(defined), a_vault(&vault)], vec![vaults]);
    assert_eq!(answer[0].0, 400, "{}", answer[0].1);
}

#[test]
fn an_entity_s_vaults_and_their_balances() {
    let fungibles = |at: Option<u64>| {
        let mut body = json!({"address": address(&account())});
        if let Some(at) = at {
            body["at_ledger_state"] = json!({"state_version": at});
        }
        (FUNGIBLES, body)
    };
    let vault = node(EntityType::InternalFungibleVault, 3);
    // An `entity_vault` key cut short, then a balance.
    let mut key = account().as_bytes().to_vec();
    key.push(1);
    stumbles(
        vec![(Table::EntityVault, key, entity_vault_value(1, 0))],
        vec![fungibles(None)],
        UNREAD,
    );
    stumbles(
        vec![(Table::VaultBalance, vault.as_bytes().to_vec(), vec![1])],
        vec![fungibles(None)],
        UNREAD,
    );
    // The vault's own details.
    let (parent, resource) = (
        parent_value(account().as_bytes(), 64),
        node(EntityType::GlobalFungibleResourceManager, 2),
    );
    let owned = (Table::Parent, vault.as_bytes().to_vec(), parent);
    let holds = (
        Table::VaultResource,
        vault.as_bytes().to_vec(),
        resource.as_bytes().to_vec(),
    );
    stumbles(
        vec![
            owned,
            holds,
            (Table::VaultBalance, vault.as_bytes().to_vec(), vec![1]),
        ],
        vec![(
            "/state/entity/details",
            json!({"addresses": [address(&vault)]}),
        )],
        UNREAD,
    );
    // Written since the asked version, so its history is read.
    let changed = (
        Table::EntityTx,
        versioned_key(account().as_bytes(), 51),
        Vec::new(),
    );
    let history = (
        Table::VaultHistory,
        versioned_key(vault.as_bytes(), 40),
        vec![1],
    );
    stumbles(vec![changed, history], vec![fungibles(Some(48))], UNREAD);
}

#[test]
fn a_vault_s_owners() {
    let ids = (
        "/state/entity/page/non-fungible-vault/ids",
        json!({"address": address(&account()), "resource_address": address(&badge()),
               "vault_address": address(&nf_vault())}),
    );
    let location = (
        "/state/non-fungible/location",
        json!({"resource_address": address(&badge()), "non_fungible_ids": ["#1#"]}),
    );
    let held = (
        Table::NfLocation,
        node_entry_key(badge().as_bytes(), &id_key(1)),
        radixd_index_store::nf_location_value(20, Some(nf_vault().as_bytes())),
    );
    let owned_by = |owner: &NodeId| {
        (
            Table::Parent,
            nf_vault().as_bytes().to_vec(),
            parent_value(owner.as_bytes(), 64),
        )
    };
    let component = node(EntityType::InternalGenericComponent, 7);
    let back = (
        Table::Parent,
        component.as_bytes().to_vec(),
        parent_value(nf_vault().as_bytes(), 64),
    );
    let malformed = (Table::Parent, nf_vault().as_bytes().to_vec(), vec![1]);
    for owners in [
        // Not a parent; an owner whose own parent is missing; two that own each other.
        vec![malformed],
        vec![owned_by(&component)],
        vec![owned_by(&component), back],
    ] {
        let mut rows = vec![held.clone()];
        rows.extend(owners);
        stumbles(rows, vec![ids.clone(), location.clone()], UNREAD);
    }
}

#[test]
fn an_id_s_mint_and_a_package_s_blueprints() {
    stumbles(
        vec![
            (
                Table::NfIdType,
                badge().as_bytes().to_vec(),
                radix_common::data::scrypto::scrypto_encode(
                    &radix_common::prelude::NonFungibleIdType::Integer,
                )
                .unwrap(),
            ),
            (
                Table::NfMint,
                node_entry_key(badge().as_bytes(), &id_key(1)),
                vec![1],
            ),
        ],
        vec![(
            "/state/non-fungible/data",
            json!({"resource_address": address(&badge()), "non_fungible_ids": ["#1#"]}),
        )],
        UNREAD,
    );
    let package = node(EntityType::GlobalPackage, 21);
    let mut touch = package.as_bytes().to_vec();
    touch.push(1);
    stumbles(
        vec![
            (
                Table::GlobalEntity,
                package.as_bytes().to_vec(),
                1u64.to_be_bytes().to_vec(),
            ),
            (Table::PackageBlueprintTouch, touch, vec![1]),
        ],
        vec![(
            "/state/package/page/blueprints",
            json!({"package_address": address(&package)}),
        )],
        UNREAD,
    );
}

#[test]
fn a_round() {
    let good = RoundInfo {
        epoch: 9,
        round: 5,
        proposer_timestamp_ms: ROUND_MS,
    };
    let round = |version: u64, row: Vec<u8>| (Table::Round, version.to_be_bytes().to_vec(), row);
    let ask = |at: Option<u64>| {
        let mut body = json!({"address": address(&account())});
        if let Some(at) = at {
            body["at_ledger_state"] = json!({"state_version": at});
        }
        (FUNGIBLES, body)
    };
    let message = "the ledger state does not read";
    let seeded_at = (Table::Checkpoint, b"seeded_at".to_vec(), vec![1]);
    stumbles(vec![seeded_at], vec![ask(Some(49))], message);
    // The top's, then an earlier version's.
    stumbles(vec![round(51, vec![1])], vec![ask(None)], message);
    let rows = vec![round(49, vec![1]), round(51, good.to_bytes().to_vec())];
    stumbles(rows, vec![ask(Some(49))], message);
    // Looking for an epoch's first version reads the top's round.
    let mut by_epoch = ask(None);
    by_epoch.1["at_ledger_state"] = json!({"epoch": 10});
    stumbles(
        vec![round(51, vec![1])],
        vec![by_epoch],
        "the index's rounds do not read",
    );
}
