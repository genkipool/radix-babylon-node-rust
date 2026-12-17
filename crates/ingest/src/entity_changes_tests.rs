use std::collections::{BTreeMap, HashMap};

use radix_common::address::{AddressBech32Decoder, AddressBech32Encoder};
use radix_common::prelude::*;

use super::{ChangeError, FeeKind, entity_changes};
use crate::non_fungible_changes;
use crate::tests::{dec, deposit_event, node, pay_event, receipt, vault_write, xrd_burn};
use crate::{Ancestry, Parent};

type Side = (Vec<(String, String)>, BTreeMap<String, String>);
/// (entity, resource) -> (added, removed), each sorted.
type NonFungibleSide = BTreeMap<(String, String), (Vec<String>, Vec<String>)>;

fn node_of(decoder: &AddressBech32Decoder, address: &str) -> NodeId {
    let (_, bytes) = decoder.validate_and_decode(address).unwrap();
    NodeId(bytes.try_into().unwrap())
}

fn kind_name(kind: FeeKind) -> &'static str {
    match kind {
        FeeKind::FeePayment => "FeePayment",
        FeeKind::FeeDistributed => "FeeDistributed",
        FeeKind::TipDistributed => "TipDistributed",
        FeeKind::RoyaltyDistributed => "RoyaltyDistributed",
    }
}

/// The seed file's vaults: each with its parent (and the parent's root) and resource.
fn seeded(decoder: &AddressBech32Decoder, path: &str) -> Ancestry {
    let seed: HashMap<String, HashMap<String, Option<String>>> =
        serde_json::from_slice(&radixd_testdata::read(path).unwrap()).unwrap();
    let mut ancestry = Ancestry::default();
    let main = PartitionNumber(64);
    for (vault, info) in &seed {
        let get = |k: &str| info.get(k).cloned().flatten().unwrap();
        let (parent, root) = (
            node_of(decoder, &get("parent")),
            node_of(decoder, &get("root")),
        );
        ancestry.seed_vault(
            node_of(decoder, vault),
            Parent {
                node: parent,
                partition: main,
            },
            node_of(decoder, &get("resource")),
        );
        if parent != root {
            ancestry.seed_vault(
                parent,
                Parent {
                    node: root,
                    partition: main,
                },
                root,
            );
        }
    }
    ancestry
}

/// The node's fungible balance changes per version and entity, from official stream pages.
fn official_changes(paths: &str) -> HashMap<u64, BTreeMap<String, Side>> {
    let mut official: HashMap<u64, BTreeMap<String, Side>> = HashMap::new();
    for path in paths.split(',') {
        let page: serde_json::Value =
            serde_json::from_slice(&radixd_testdata::read(path).unwrap()).unwrap();
        for t in page["transactions"].as_array().unwrap() {
            let v = t["resultant_state_identifiers"]["state_version"]
                .as_u64()
                .unwrap();
            let mut entities = BTreeMap::new();
            for e in t["balance_changes"]["fungible_entity_balance_changes"]
                .as_array()
                .into_iter()
                .flatten()
            {
                let mut fee: Vec<(String, String)> = e["fee_balance_changes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|f| {
                        (
                            f["type"].as_str().unwrap().into(),
                            f["balance_change"].as_str().unwrap().into(),
                        )
                    })
                    .collect();
                fee.sort();
                let non_fee = e["non_fee_balance_changes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|f| {
                        (
                            f["resource_address"].as_str().unwrap().into(),
                            f["balance_change"].as_str().unwrap().into(),
                        )
                    })
                    .collect();
                entities.insert(
                    e["entity_address"].as_str().unwrap().to_string(),
                    (fee, non_fee),
                );
            }
            official.insert(v, entities);
        }
    }
    official
}

/// The node's non-fungible changes per version, from official stream pages.
fn official_non_fungible(paths: &str) -> HashMap<u64, NonFungibleSide> {
    let sorted = |v: &serde_json::Value| {
        let mut ids: Vec<String> = v
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i.as_str().unwrap().to_string())
            .collect();
        ids.sort();
        ids
    };
    let mut out = HashMap::new();
    for path in paths.split(',') {
        let page: serde_json::Value =
            serde_json::from_slice(&radixd_testdata::read(path).unwrap()).unwrap();
        for t in page["transactions"].as_array().unwrap() {
            let v = t["resultant_state_identifiers"]["state_version"]
                .as_u64()
                .unwrap();
            let changes = t["balance_changes"]["non_fungible_entity_balance_changes"]
                .as_array()
                .into_iter()
                .flatten();
            let side: NonFungibleSide = changes
                .map(|e| {
                    let key = (
                        e["entity_address"].as_str().unwrap().into(),
                        e["resource_address"].as_str().unwrap().into(),
                    );
                    (key, (sorted(&e["added"]), sorted(&e["removed"])))
                })
                .collect();
            out.insert(v, side);
        }
    }
    out
}

/// The node's own `balance_changes` (`RADIXD_BALANCE_PAGES`, official stream with
/// `balance_changes=true`) against the ones derived from the N10a receipts of the same versions
/// (`RADIXD_N10A_PAGES`). Vaults made before the window are seeded (`RADIXD_VAULT_SEED`: vault ->
/// parent, root and resource, from the Engine State API), standing in for the state an indexer
/// carries from genesis; everything else comes from the signed receipts.
#[test]
#[cfg_attr(miri, ignore = "reads the zstd-packed corpus: C code Miri cannot run")]
fn entity_changes_match_the_node_s_balance_changes() {
    let env = radixd_testdata::var_or_mainnet;
    let net = NetworkDefinition::mainnet();
    let (decoder, encoder) = (
        AddressBech32Decoder::new(&net),
        AddressBech32Encoder::new(&net),
    );
    let mut ancestry = seeded(&decoder, &env("RADIXD_VAULT_SEED"));
    let official = official_changes(&env("RADIXD_BALANCE_PAGES"));
    let official_nf = official_non_fungible(&env("RADIXD_BALANCE_PAGES"));
    let mut non_fungible = 0;
    let (mut transactions, mut entities) = (0, 0);
    let started = std::time::Instant::now();
    for path in env("RADIXD_N10A_PAGES").split(',') {
        let body = radixd_testdata::read(path).unwrap();
        let first = serde_json::from_slice::<serde_json::Value>(&body).unwrap()["transactions"][0]
            ["state_version"]
            .as_u64()
            .unwrap();
        let page = radixd_ledger_source::parse_page(&body, first, 1000, 1 << 30).unwrap();
        for t in &page.transactions {
            let r = radixd_ledger_types::decode_receipt(&t.receipt).unwrap();
            ancestry.learn_from(&r).unwrap();
            let ours: BTreeMap<String, Side> = entity_changes(&r, &ancestry)
                .unwrap_or_else(|e| panic!("{e:?} at {}", t.state_version))
                .into_iter()
                .map(|c| {
                    let mut fee: Vec<(String, String)> = c
                        .fee
                        .iter()
                        .map(|(k, a)| (kind_name(*k).to_string(), a.to_string()))
                        .collect();
                    fee.sort();
                    let non_fee = c
                        .non_fee
                        .iter()
                        .map(|(r, a)| (encoder.encode(r.as_bytes()).unwrap(), a.to_string()))
                        .collect();
                    (encoder.encode(c.entity.as_bytes()).unwrap(), (fee, non_fee))
                })
                .collect();
            let want = official
                .get(&t.state_version)
                .unwrap_or_else(|| panic!("no official {}", t.state_version));
            assert_eq!(&ours, want, "version {}", t.state_version);
            let ours_nf: NonFungibleSide = non_fungible_changes(&r, &ancestry)
                .unwrap_or_else(|e| panic!("{e:?} at {}", t.state_version))
                .into_iter()
                .map(|c| {
                    let ids = |list: &[NonFungibleLocalId]| {
                        let mut ids: Vec<String> = list.iter().map(ToString::to_string).collect();
                        ids.sort();
                        ids
                    };
                    let key = (
                        encoder.encode(c.entity.as_bytes()).unwrap(),
                        encoder.encode(c.resource.as_bytes()).unwrap(),
                    );
                    (key, (ids(&c.added), ids(&c.removed)))
                })
                .collect();
            assert_eq!(
                Some(&ours_nf),
                official_nf.get(&t.state_version),
                "non-fungible, version {}",
                t.state_version
            );
            non_fungible += ours_nf.len();
            transactions += 1;
            entities += ours.len();
        }
    }
    assert!(transactions > 0);
    eprintln!(
        "{transactions} transactions, {entities} fungible and {non_fungible} non-fungible entity changes equal to the node's, in {:.1} ms",
        started.elapsed().as_secs_f64() * 1e3
    );
}

#[test]
fn a_paid_fee_is_split_as_the_node_splits_it() {
    let (account, vault) = (
        node(EntityType::GlobalAccount, 30),
        node(EntityType::InternalFungibleVault, 31),
    );
    let (pool, pool_vault) = (
        node(EntityType::GlobalOneResourcePool, 32),
        node(EntityType::InternalFungibleVault, 33),
    );
    let token = node(EntityType::GlobalFungibleResourceManager, 34);
    let cm_vault = node(EntityType::InternalFungibleVault, 35);
    let xrd = XRD.into_node_id();
    let mut a = Ancestry::default();
    let main = PartitionNumber(64);
    a.seed_vault(
        vault,
        Parent {
            node: account,
            partition: main,
        },
        xrd,
    );
    a.seed_vault(
        pool_vault,
        Parent {
            node: pool,
            partition: main,
        },
        token,
    );
    a.seed_vault(
        cm_vault,
        Parent {
            node: CONSENSUS_MANAGER.into_node_id(),
            partition: main,
        },
        xrd,
    );
    // The account pays 3 (network fee 2, tip 1) and sends 10 XRD worth of token... from the pool.
    let mut r = receipt(vec![
        pay_event(vault, "3"),
        deposit_event("2"),
        xrd_burn("1"),
    ]);
    vault_write(&mut r, vault, "100", "97");
    vault_write(&mut r, pool_vault, "50", "40");
    vault_write(&mut r, cm_vault, "0", "2");
    let mut out = entity_changes(&r, &a).unwrap();
    out.sort_by_key(|c| c.entity);
    let by = |e: NodeId| out.iter().find(|c| c.entity == e).unwrap().clone();
    assert_eq!(by(account).fee, vec![(FeeKind::FeePayment, dec("-3"))]);
    assert!(by(account).non_fee.is_empty());
    assert_eq!(by(pool).non_fee.get(&token), Some(&dec("-10")));
    let cm = by(CONSENSUS_MANAGER.into_node_id());
    assert_eq!(
        cm.fee,
        vec![
            (FeeKind::FeeDistributed, dec("1")),
            (FeeKind::TipDistributed, dec("1"))
        ]
    );
    assert!(cm.non_fee.is_empty());
}

#[test]
fn a_vault_with_no_known_owner_is_an_error() {
    let vault = node(EntityType::InternalFungibleVault, 36);
    let mut r = receipt(vec![]);
    vault_write(&mut r, vault, "1", "2");
    assert_eq!(
        entity_changes(&r, &Ancestry::default()),
        Err(ChangeError::UnknownOwner(vault))
    );
    let mut a = Ancestry::default();
    a.learn_from(&r).unwrap();
    let owner = node(EntityType::GlobalAccount, 37);
    a.seed_vault(
        vault,
        Parent {
            node: owner,
            partition: PartitionNumber(64),
        },
        owner,
    );
    assert!(entity_changes(&r, &a).is_ok());
}
