#![allow(clippy::unwrap_used, clippy::panic, reason = "tests")]

use std::str::FromStr;

use radix_common::address::{AddressBech32Decoder, AddressBech32Encoder};
use radix_common::data::scrypto::scrypto_encode;
use radix_common::math::Decimal;
use radix_common::network::NetworkDefinition;
use radix_common::prelude::NonFungibleLocalId;
use radix_common::types::{EntityType, NodeId};
use radixd_index_store::{
    Batch, Store, Table, nf_order_key, nf_order_value, vault_balance_value, versioned_key,
};
use serde_json::Value;

use super::{VaultDetailsError, vault_details};
use crate::fungibles::FungiblesError;

fn mainnet() -> (AddressBech32Decoder, AddressBech32Encoder) {
    let n = NetworkDefinition::mainnet();
    (AddressBech32Decoder::new(&n), AddressBech32Encoder::new(&n))
}

fn node_of(dec: &AddressBech32Decoder, a: &Value) -> NodeId {
    let (_, bytes) = dec.validate_and_decode(a.as_str().unwrap()).unwrap();
    NodeId(bytes.try_into().unwrap())
}

fn attos(amount: Decimal) -> [u8; 24] {
    amount.attos().to_le_bytes()
}

/// Writes what the indexer writes for a vault the Gateway described in `details`: its
/// resource, its balance and when it was written, and its ids in the order answered.
fn put_vault(store: &Store, dec: &AddressBech32Decoder, details: &Value) -> NodeId {
    let balance = &details["balance"];
    let vault = node_of(dec, &balance["vault_address"]);
    let written = balance["last_updated_at_state_version"].as_u64().unwrap();
    let amount = match balance.get("amount") {
        Some(a) => Decimal::from_str(a.as_str().unwrap()).unwrap(),
        None => Decimal::from(balance["total_count"].as_u64().unwrap()),
    };
    let mut b = Batch::new(1, 1);
    b.put(
        Table::VaultResource,
        vault.as_bytes().to_vec(),
        node_of(dec, &details["resource_address"])
            .as_bytes()
            .to_vec(),
    );
    b.put(
        Table::VaultBalance,
        vault.as_bytes().to_vec(),
        vault_balance_value(attos(amount), written),
    );
    if let Some(ids) = balance["items"].as_array() {
        for (place, id) in ids.iter().rev().enumerate() {
            let id = NonFungibleLocalId::from_str(id.as_str().unwrap()).unwrap();
            b.put(
                Table::NfOrder,
                nf_order_key(vault.as_bytes(), 1, u32::try_from(place).unwrap()),
                nf_order_value(true, &scrypto_encode(&id).unwrap()),
            );
        }
    }
    store.seed(b.puts()).unwrap();
    vault
}

/// The current `details` of 228 non-fungible vaults (ids included) and 42 fungible ones, as the
/// mainnet Gateway answered (`vault-details.jsonl.zst`, `details_vault_probe.py`), rebuilt
/// from what they say and written the same.
#[test]
fn recorded_vault_details_come_out_the_same() {
    let kept = radixd_testdata::read(
        radixd_testdata::mainnet_dir().join("../gateway-mainnet/vault-details.jsonl.zst"),
    )
    .unwrap();
    let (dec, enc) = mainnet();
    let (mut fungible, mut non_fungible) = (0, 0);
    // Each vault once: one index holds them all.
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    for line in String::from_utf8(kept).unwrap().lines() {
        let record: Value = serde_json::from_str(line).unwrap();
        for item in record["answer"]["items"].as_array().unwrap() {
            let want = &item["details"];
            let vault = put_vault(&store, &dec, want);
            let ours = vault_details(&store.view(), &enc, &vault, u64::MAX, Some(50_000)).unwrap();
            assert_eq!(ours.as_ref(), Some(want), "{}", item["address"]);
            match want["type"].as_str() {
                Some("FungibleVault") => fungible += 1,
                _ => non_fungible += 1,
            }
        }
    }
    assert_eq!((fungible, non_fungible), (42, 228));
}

use radixd_ledger_types::test_support::test_node as node;

/// Ids only when asked, the cursor after a full page, `None` where the index cannot tell,
/// and a resource row of the wrong length refused.
#[test]
fn ids_when_asked_none_where_unknown_and_a_bad_row_refused() {
    let (_, enc) = mainnet();
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let resource = node(EntityType::GlobalNonFungibleResourceManager, 1);
    let vault = node(EntityType::InternalNonFungibleVault, 2);
    let mut b = Batch::new(1, 1);
    b.put(
        Table::VaultResource,
        vault.as_bytes().to_vec(),
        resource.as_bytes().to_vec(),
    );
    b.put(
        Table::VaultBalance,
        vault.as_bytes().to_vec(),
        vault_balance_value(attos(Decimal::from(101)), 50),
    );
    b.put(
        Table::VaultHistory,
        versioned_key(vault.as_bytes(), 20),
        attos(Decimal::from(3)).to_vec(),
    );
    for i in 0..101u32 {
        b.put(
            Table::NfOrder,
            nf_order_key(vault.as_bytes(), 1, i),
            nf_order_value(
                true,
                &scrypto_encode(&NonFungibleLocalId::integer(i.into())).unwrap(),
            ),
        );
    }
    store.seed(b.puts()).unwrap();

    let full = vault_details(&store.view(), &enc, &vault, 60, Some(50_000))
        .unwrap()
        .unwrap();
    let balance = &full["balance"];
    assert_eq!(full["type"], "NonFungibleVault");
    assert_eq!(balance["total_count"], 101);
    assert_eq!(balance["items"].as_array().unwrap().len(), 100);
    assert_eq!(balance["items"][0], "#100#");
    assert!(balance["next_cursor"].is_string());
    assert_eq!(balance["last_updated_at_state_version"], 50);

    // Before the current balance was written: from the history, ids left out when not asked.
    let older = vault_details(&store.view(), &enc, &vault, 30, None)
        .unwrap()
        .unwrap();
    assert_eq!(
        older["balance"],
        serde_json::json!({
            "total_count": 3,
            "vault_address": enc.encode(vault.as_bytes()).unwrap(),
            "last_updated_at_state_version": 20,
        })
    );
    // Before any balance; a vault the index does not know; an entity that is no vault.
    assert_eq!(
        vault_details(&store.view(), &enc, &vault, 10, Some(50_000)).unwrap(),
        None
    );
    let unknown = node(EntityType::InternalFungibleVault, 3);
    assert_eq!(
        vault_details(&store.view(), &enc, &unknown, 60, Some(50_000)).unwrap(),
        None
    );
    assert_eq!(
        vault_details(&store.view(), &enc, &resource, 60, Some(50_000)).unwrap(),
        None
    );

    let mut bad = Batch::new(1, 1);
    bad.put(
        Table::VaultResource,
        unknown.as_bytes().to_vec(),
        vec![1; 29],
    );
    store.seed(bad.puts()).unwrap();
    assert!(matches!(
        vault_details(&store.view(), &enc, &unknown, 60, Some(50_000)),
        Err(VaultDetailsError::Unread(FungiblesError::BadRow(_)))
    ));
}

/// At an earlier version a vault's ids are answered only when the index can tell they are the
/// same: not once the vault is deleted, nor when its owner is unknown, nor from a bad row.
#[test]
fn earlier_ids_are_refused_when_the_index_cannot_tell_them_unchanged() {
    let (_, enc) = mainnet();
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let resource = node(EntityType::GlobalNonFungibleResourceManager, 1);
    let [deleted, orphan, bad] = [2, 3, 4].map(|n| node(EntityType::InternalNonFungibleVault, n));
    let one = attos(Decimal::ONE);
    let mut b = Batch::new(1, 60);
    for vault in [deleted, orphan, bad] {
        let vault = vault.as_bytes();
        b.put(
            Table::VaultResource,
            vault.to_vec(),
            resource.as_bytes().to_vec(),
        );
        b.put(Table::VaultHistory, versioned_key(vault, 20), one.to_vec());
    }
    for vault in [orphan, bad] {
        let row = vault_balance_value(one, 20);
        b.put(Table::VaultBalance, vault.as_bytes().to_vec(), row);
    }
    b.put(Table::Parent, bad.as_bytes().to_vec(), vec![1]);
    store.commit(&b).unwrap();
    let at =
        |vault: &NodeId, version| vault_details(&store.view(), &enc, vault, version, Some(50_000));
    for vault in [deleted, orphan] {
        let earlier = at(&vault, 50);
        assert!(
            matches!(earlier, Err(VaultDetailsError::IdsChanged)),
            "{earlier:?}"
        );
    }
    let earlier = at(&bad, 50);
    assert!(
        matches!(earlier, Err(VaultDetailsError::Unread(FungiblesError::BadRow(ref r))) if r.starts_with("vault ")),
        "{earlier:?}"
    );
}
