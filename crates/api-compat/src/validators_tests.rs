//! A list of made-up validators: its order, its pages, the active set and the fee factor.

use radix_common::data::scrypto::model::Own;
use radix_common::data::scrypto::{ScryptoEncode, ScryptoValue, scrypto_decode, scrypto_encode};
use radix_common::network::NetworkDefinition;
use radix_common::prelude::{Epoch, ResourceAddress};
use radixd_index_store::{Store, entity_vault_value, substate_key, vault_balance_value};
use radixd_ledger_types::test_support::test_node as node;

use super::*;
use crate::details_state::validator::FeeChange;

/// A field substate as the node stores it: `V1 { payload: V1(value), lock }`.
fn field_row(value: &impl ScryptoEncode) -> Vec<u8> {
    let v1 = |fields| ScryptoValue::Enum {
        discriminator: 0,
        fields,
    };
    let value = scrypto_decode(&scrypto_encode(value).unwrap()).unwrap();
    let fields = vec![v1(vec![value]), v1(vec![])];
    scrypto_encode(&v1(vec![ScryptoValue::Tuple { fields }])).unwrap()
}

fn validator(n: u8) -> NodeId {
    node(EntityType::GlobalValidator, n)
}

/// The vaults of validator `n`: its stake's, then the other three.
fn vaults(n: u8) -> [NodeId; 4] {
    [0, 1, 2, 3].map(|i| node(EntityType::InternalFungibleVault, 4 * n + i))
}

fn state(n: u8) -> ValidatorState {
    let resource = |kind| ResourceAddress::try_from(node(kind, n)).unwrap();
    let [stake, pending, locked, unlocking] = vaults(n).map(Own);
    ValidatorState {
        sorted_key: None,
        key: Secp256k1PublicKey([n; 33]),
        is_registered: true,
        accepts_delegated_stake: true,
        validator_fee_factor: "0.02".parse().unwrap(),
        validator_fee_change_request: None,
        stake_unit_resource: resource(EntityType::GlobalFungibleResourceManager),
        stake_xrd_vault_id: stake,
        claim_nft: resource(EntityType::GlobalNonFungibleResourceManager),
        pending_xrd_withdraw_vault_id: pending,
        locked_owner_stake_unit_vault_id: locked,
        pending_owner_stake_unit_unlock_vault_id: unlocking,
        pending_owner_stake_unit_withdrawals: BTreeMap::new(),
        already_unlocked_owner_stake_unit_amount: Decimal::ZERO,
    }
}

pub(crate) type Rows3 = Vec<(Table, Vec<u8>, Vec<u8>)>;

fn substate(node: &NodeId, field: u8, version: u64, row: Vec<u8>) -> (Table, Vec<u8>, Vec<u8>) {
    let key = substate_key(node.as_bytes(), MAIN_FIELDS, &[field], version);
    (Table::Substate, key, row)
}

/// Validator `n`, created at `created` with its stake vault the `place`-th of its transaction.
pub(crate) fn validator_rows(n: u8, created: u64, place: u32) -> Rows3 {
    let me = validator(n);
    let mut rows = vec![
        (
            Table::GlobalEntity,
            me.as_bytes().to_vec(),
            created.to_be_bytes().to_vec(),
        ),
        substate(&me, 0, created, field_row(&state(n))),
        (
            Table::EntityVault,
            entity_vault_key(
                me.as_bytes(),
                XRD.as_node_id().as_bytes(),
                vaults(n)[0].as_bytes(),
            ),
            entity_vault_value(created, place),
        ),
    ];
    for (i, vault) in (0u64..).zip(vaults(n)) {
        let attos = Decimal::from(10 * u64::from(n) + i).attos().to_le_bytes();
        rows.push((
            Table::VaultBalance,
            vault.as_bytes().to_vec(),
            vault_balance_value(attos, created + i),
        ));
    }
    rows
}

/// The active set `stakes` written at `version`.
pub(crate) fn active_set(version: u64, stakes: &[(u8, Decimal)]) -> (Table, Vec<u8>, Vec<u8>) {
    let set = ActiveSet {
        validators_by_stake_desc: stakes
            .iter()
            .map(|(n, stake)| {
                let key = Secp256k1PublicKey([*n; 33]);
                let address = ComponentAddress::try_from(validator(*n)).unwrap();
                (address, ActiveValidator { key, stake: *stake })
            })
            .collect(),
    };
    let row = field_row(&set);
    substate(
        CONSENSUS_MANAGER.as_node_id(),
        VALIDATOR_SET_FIELD,
        version,
        row,
    )
}

struct Lab(
    #[allow(dead_code, reason = "kept until dropped")] tempfile::TempDir,
    Store,
);

impl Lab {
    fn new(rows: &Rows3) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), false).unwrap();
        store.seed(rows).unwrap();
        Self(dir, store)
    }

    fn page(&self, at: u64, cursor: Option<&str>, limit: usize) -> Result<Value, ListError> {
        let enc = AddressBech32Encoder::new(&NetworkDefinition::stokenet());
        validators_page(&self.1.view(), &enc, (at, 7), (cursor, limit))
            .map(|page| serde_json::to_value(page).unwrap())
    }
}

fn address(n: u8) -> String {
    let enc = AddressBech32Encoder::new(&NetworkDefinition::stokenet());
    enc.encode(validator(n).as_bytes()).unwrap()
}

fn listed(page: &Value) -> Vec<&str> {
    let items = page["items"].as_array().unwrap();
    items
        .iter()
        .map(|i| i["address"].as_str().unwrap())
        .collect()
}

/// Four validators: 3 and 1 made by one transaction in that order, 2 later, 4 after version 50.
fn four() -> Lab {
    let mut rows = validator_rows(1, 3, 4);
    rows.extend(validator_rows(3, 3, 0));
    rows.extend(validator_rows(2, 20, 0));
    rows.extend(validator_rows(4, 51, 0));
    rows.push(active_set(3, &[]));
    rows.push(active_set(
        30,
        &[(1, Decimal::from(2)), (3, Decimal::from(1))],
    ));
    rows.push(active_set(60, &[(4, Decimal::from(5))]));
    Lab::new(&rows)
}

#[test]
fn validators_come_as_they_were_created_a_page_at_a_time() {
    let lab = four();
    let all = lab.page(50, None, 10).unwrap();
    assert_eq!(listed(&all), [address(3), address(1), address(2)]);
    assert_eq!(all["total_count"], 3);
    assert!(all.get("next_cursor").is_none());

    let first = lab.page(50, None, 2).unwrap();
    assert_eq!(listed(&first), [address(3), address(1)]);
    assert_eq!(first["total_count"], 3);
    let next = first["next_cursor"].as_str().unwrap();
    let last = lab.page(50, Some(next), 2).unwrap();
    assert_eq!(listed(&last), [address(2)]);
    assert_eq!(last["total_count"], 1);
    assert!(last.get("next_cursor").is_none());

    let full = lab.page(50, None, 3).unwrap();
    assert!(full.get("next_cursor").is_none());
    // The version that created one lists it.
    let there = |at| validators_at(&lab.1.view(), at).unwrap().len();
    assert_eq!((there(50), there(51)), (3, 4));
}

#[test]
fn the_active_set_is_the_one_of_the_version_s_epoch() {
    let lab = four();
    let page = lab.page(59, None, 10).unwrap();
    let items = page["items"].as_array().unwrap();
    assert_eq!(
        items[0]["active_in_epoch"],
        json!({
            "stake": "1",
            "stake_percentage": 33.333_333_333_333_336,
            "key": {"key_type": "EcdsaSecp256k1", "key_hex": "03".repeat(33)},
        })
    );
    assert_eq!(
        items[1]["active_in_epoch"]["stake_percentage"],
        66.666_666_666_666_67
    );
    assert!(items[2].get("active_in_epoch").is_none());

    let page = lab.page(60, None, 10).unwrap();
    let items = page["items"].as_array().unwrap();
    assert!(items[0].get("active_in_epoch").is_none());
    assert_eq!(items[3]["active_in_epoch"]["stake_percentage"], 100.0);
}

#[test]
fn before_the_first_epoch_change_none_are_listed() {
    let page = four().page(29, None, 10).unwrap();
    assert_eq!(page, json!({"total_count": 0, "items": []}));
}

#[test]
fn an_item_tells_its_four_vaults() {
    let page = four().page(50, None, 1).unwrap();
    let item = &page["items"][0];
    let enc = AddressBech32Encoder::new(&NetworkDefinition::stokenet());
    for (i, name) in [
        "stake_vault",
        "pending_xrd_withdraw_vault",
        "locked_owner_stake_unit_vault",
        "pending_owner_stake_unit_unlock_vault",
    ]
    .into_iter()
    .enumerate()
    {
        let wanted = json!({
            "balance": (30 + i).to_string(),
            "last_changed_at_state_version": 3 + i,
            "address": enc.encode(vaults(3)[i].as_bytes()).unwrap(),
        });
        assert_eq!(item[name], wanted, "{name}");
    }
    assert_eq!(
        item["state"]["stake_xrd_vault"]["entity_address"],
        item["stake_vault"]["address"]
    );
    assert_eq!(item["metadata"], json!({"total_count": 0, "items": []}));
}

#[test]
fn a_fee_change_is_pending_until_its_epoch() {
    let mut state = state(1);
    let now = json!({"current": {"fee_factor": "0.02"}});
    assert_eq!(fee_factor(&state, 7), now);
    state.validator_fee_change_request = Some(FeeChange {
        epoch_effective: Epoch::of(8),
        new_fee_factor: "0.5".parse().unwrap(),
    });
    let pending = json!({
        "current": {"fee_factor": "0.02"},
        "pending": {"fee_factor": "0.5", "epoch_effective": 8},
    });
    assert_eq!(fee_factor(&state, 7), pending);
    let changed = json!({"current": {"fee_factor": "0.5"}});
    assert_eq!(fee_factor(&state, 8), changed);
    assert_eq!(fee_factor(&state, 9), changed);
}

#[test]
fn what_the_index_does_not_hold_is_not_made_up() {
    let without_set = Lab::new(&validator_rows(1, 3, 0));
    assert!(matches!(
        without_set.page(50, None, 10),
        Err(ListError::NoActiveSet)
    ));
    // The last of its vaults was written at 6, and what it held before is not kept.
    let mut rows = validator_rows(1, 3, 0);
    rows.push(active_set(4, &[(1, Decimal::from(1))]));
    let lab = Lab::new(&rows);
    assert!(matches!(lab.page(5, None, 10), Err(ListError::NoHistory)));
    assert!(lab.page(6, None, 10).is_ok());
}

/// A row that is not what the index writes, and an active set whose stakes add up to nothing.
#[test]
fn what_does_not_read_is_an_error() {
    let mut key = validator(1).as_bytes().to_vec();
    key.pop();
    let created = 3u64.to_be_bytes().to_vec();
    let mut cut = validator_rows(1, 3, 0);
    cut.push(active_set(4, &[(1, Decimal::from(1))]));
    cut.push((Table::GlobalEntity, key, created));
    let mut nothing = validator_rows(1, 3, 0);
    nothing.push(active_set(4, &[(1, Decimal::ZERO)]));
    for rows in [cut, nothing] {
        assert!(matches!(
            Lab::new(&rows).page(50, None, 10),
            Err(ListError::Unread(DataError::Malformed))
        ));
    }
}
