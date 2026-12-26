use super::*;

#[test]
fn every_balance_write_and_a_deletion_go_into_the_vault_s_history() {
    #![allow(clippy::unwrap_used, reason = "test")]
    use radixd_ledger_types::SubstateChangeAction::{Create, Delete, Update};
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let owner = node(EntityType::GlobalAccount, 1);
    let resource = node(EntityType::GlobalFungibleResourceManager, 2);
    let vault = node(EntityType::InternalFungibleVault, 3);
    let mut a = Ancestry::default();
    a.seed_vault(
        vault,
        radixd_ingest::Parent {
            node: owner,
            partition: PartitionNumber(64),
        },
        resource,
    );
    let five = balance_field(Decimal::from(5));
    let seven = balance_field(Decimal::from(7));
    let stretch = [
        (10, balance(vault, Create { new: five.clone() })),
        (
            11,
            balance(
                vault,
                Update {
                    new: seven.clone(),
                    previous: five,
                },
            ),
        ),
        (12, balance(vault, Delete { previous: seven })),
    ];
    store
        .commit(&stretch_batch(&stretch, &mut a, &store).unwrap())
        .unwrap();
    let history = store
        .scan_prefix(Table::VaultHistory, vault.as_bytes())
        .unwrap();
    assert_eq!(
        history,
        vec![
            (
                versioned_key(vault.as_bytes(), 10),
                attos(Decimal::from(5)).to_vec()
            ),
            (
                versioned_key(vault.as_bytes(), 11),
                attos(Decimal::from(7)).to_vec()
            ),
            (versioned_key(vault.as_bytes(), 12), Vec::new()),
        ]
    );
    assert_eq!(
        store.lookup(Table::VaultBalance, vault.as_bytes()),
        Ok(None)
    );
}

/// Simulated: in a real ledger the receipt that makes a vault also says who owns it.
#[test]
fn a_new_vault_of_no_known_owner_or_resource_stops_the_stretch() {
    #![allow(clippy::unwrap_used, reason = "test")]
    use radixd_ledger_types::SubstateChangeAction::Create;
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let vault = node(EntityType::InternalFungibleVault, 3);
    let mut ancestry = Ancestry::default();
    let refusal = |ancestry: &mut Ancestry| {
        let new = balance_field(Decimal::from(5));
        let made = balance(vault, Create { new });
        stretch_batch(&[(10, made)], ancestry, &store).unwrap_err()
    };
    assert_eq!(
        refusal(&mut ancestry),
        IndexError::Changes(10, ChangeError::UnknownOwner(vault))
    );
    let owner = radixd_ingest::Parent {
        node: node(EntityType::GlobalAccount, 1),
        partition: PartitionNumber(64),
    };
    ancestry.restore_parent(vault, owner);
    assert_eq!(
        refusal(&mut ancestry),
        IndexError::Changes(10, ChangeError::UnknownResource(vault))
    );
}

#[test]
fn a_quiet_stretch_moves_the_cursor_and_writes_nothing_else() {
    #![allow(clippy::unwrap_used, reason = "test")]
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let r = empty_receipt();
    let b = stretch_batch(
        &[(10, r.clone()), (11, r)],
        &mut Ancestry::default(),
        &store,
    )
    .unwrap();
    assert_eq!((b.first(), b.last(), b.len()), (10, 11, 0));
}
