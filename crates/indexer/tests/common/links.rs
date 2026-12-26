//! The owners and resources of what was made before the corpus' pages.
#![allow(clippy::unwrap_used, reason = "tests")]

use std::collections::HashMap;

use radix_common::address::AddressBech32Decoder;
use radix_common::network::NetworkDefinition;
use radix_common::types::{NodeId, PartitionNumber};
use radixd_ingest::{Ancestry, Parent};
use serde_json::Value;

pub(crate) fn node_of(address: &str) -> NodeId {
    let decoder = AddressBech32Decoder::new(&NetworkDefinition::mainnet());
    let (_, bytes) = decoder.validate_and_decode(address).unwrap();
    NodeId(bytes.try_into().unwrap())
}

fn corpus(name: &str) -> HashMap<String, Value> {
    serde_json::from_slice(&radixd_testdata::read(radixd_testdata::mainnet(name)).unwrap()).unwrap()
}

/// Each node's owner, and each vault's resource.
pub(crate) fn links() -> (HashMap<NodeId, Parent>, HashMap<NodeId, NodeId>) {
    let (mut parents, mut resources) = (HashMap::new(), HashMap::new());
    let owner = |address: &Value| Parent {
        node: node_of(address.as_str().unwrap()),
        partition: PartitionNumber(64),
    };
    for (store, component) in corpus("kv-owners") {
        parents.insert(node_of(&store), owner(&component));
    }
    for seed in ["vault-seed", "epoch-vault-seed"] {
        for (vault, info) in corpus(seed) {
            let vault = node_of(&vault);
            parents.insert(vault, owner(&info["parent"]));
            resources.insert(vault, owner(&info["resource"]).node);
            if info["parent"] != info["root"] {
                parents.insert(owner(&info["parent"]).node, owner(&info["root"]));
            }
        }
    }
    (parents, resources)
}

/// An ancestry that knows them.
pub(crate) fn seeded() -> Ancestry {
    let mut ancestry = Ancestry::default();
    let (parents, resources) = links();
    for (node, parent) in parents {
        ancestry.restore_parent(node, parent);
    }
    for (vault, resource) in resources {
        ancestry.restore_resource(vault, resource);
    }
    ancestry
}
