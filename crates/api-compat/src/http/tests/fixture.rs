//! What several routes' tests share: made-up rows over the [`index`] fixture, and the entities and
//! cases of the recorded answers.

use super::*;
use crate::http::parse::decode_address;
use crate::support_tests::TableRow;

/// The entity a mainnet address names.
pub(super) fn entity(address: &str) -> NodeId {
    decode_address(address, &NetworkDefinition::mainnet()).unwrap()
}

/// The cases under `part` in a file of recorded answers.
pub(super) fn cases(file: &str, part: &str) -> Vec<Value> {
    let file: Value = serde_json::from_str(file).unwrap();
    file[part].as_array().unwrap().clone()
}

/// What each `(route, body)` answers over the [`index`] fixture with `rows` written at 51.
pub(super) fn answers(rows: Vec<TableRow>, asked: Vec<(&'static str, Value)>) -> Vec<(u16, Value)> {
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

/// The global entities' `global_entity` rows: created at `at`.
fn created_at(rows: &mut Batch, entities: &[NodeId], at: u64) {
    for entity in entities {
        rows.put(
            Table::GlobalEntity,
            entity.as_bytes().to_vec(),
            at.to_be_bytes().to_vec(),
        );
    }
}

/// What the [`index`] fixture holds: an account with 1.5 of one resource (vault created at 12,
/// written at 40) and two non-fungibles, and a transaction at 45 that changed the balances of a
/// second account.
pub(super) fn holdings() -> Batch {
    let account = node(EntityType::GlobalAccount, 1);
    let resource = node(EntityType::GlobalFungibleResourceManager, 2);
    let vault = node(EntityType::InternalFungibleVault, 3);
    let mut rows = Batch::new(1, 46);
    // As in a real index, the global entities have their creation (before the first round).
    let nft = node(EntityType::GlobalNonFungibleResourceManager, 5);
    created_at(&mut rows, &[account, resource, nft], 1);
    rows.put(
        Table::EntityVault,
        [account.as_bytes(), resource.as_bytes(), vault.as_bytes()].concat(),
        entity_vault_value(12, 0),
    );
    let attos = radix_common::math::Decimal::try_from("1.5")
        .unwrap()
        .attos()
        .to_le_bytes();
    rows.put(
        Table::VaultBalance,
        vault.as_bytes().to_vec(),
        vault_balance_value(attos, 40),
    );
    // A non-fungible vault holding #1 (seen at 20) and #6 (seen at 30).
    let nf_vault = node(EntityType::InternalNonFungibleVault, 6);
    rows.put(
        Table::EntityVault,
        [account.as_bytes(), nft.as_bytes(), nf_vault.as_bytes()].concat(),
        entity_vault_value(20, 0),
    );
    rows.put(
        Table::VaultBalance,
        nf_vault.as_bytes().to_vec(),
        vault_balance_value(
            radix_common::math::Decimal::from(2).attos().to_le_bytes(),
            30,
        ),
    );
    for (first, n) in [(20u64, 1u64), (30, 6)] {
        rows.put(
            Table::NfOrder,
            nf_order_key(nf_vault.as_bytes(), first, 0),
            nf_order_value(
                true,
                &radix_common::data::scrypto::scrypto_encode(
                    &radix_common::prelude::NonFungibleLocalId::integer(n),
                )
                .unwrap(),
            ),
        );
    }
    let other = node(EntityType::GlobalAccount, 9);
    rows.put(
        Table::EntityTx,
        [other.as_bytes(), &45u64.to_be_bytes()[..]].concat(),
        Vec::new(),
    );
    rows
}
