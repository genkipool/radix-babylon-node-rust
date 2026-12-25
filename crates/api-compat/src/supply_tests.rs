use radix_common::math::U256;
use radix_common::prelude::EntityType;
use radixd_index_store::Batch;
use radixd_index_store::Store;

use super::*;

fn resource(n: u8) -> NodeId {
    let mut bytes = [n; NodeId::LENGTH];
    bytes[0] = EntityType::GlobalFungibleResourceManager as u8;
    NodeId(bytes)
}

fn attos(tokens: u64) -> U256 {
    U256::from(tokens) * U256::from(1_000_000_000_000_000_000u64)
}

fn row(of: &NodeId, version: u64) -> Vec<u8> {
    [of.as_bytes(), &version.to_be_bytes()[..]].concat()
}

#[test]
fn totals_are_read_at_a_version_only_from_an_index_that_holds_them_from_genesis() {
    #![allow(clippy::unwrap_used, reason = "test")]
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let (a, b, c) = (resource(1), resource(2), resource(3));
    let at_5 = Supply {
        minted: attos(10),
        burned: U256::ZERO,
    };
    let at_9 = Supply {
        minted: attos(10),
        burned: attos(4),
    };
    let mut batch = Batch::new(1, 9);
    batch.put(Table::ResourceSupply, row(&a, 5), at_5.to_bytes().to_vec());
    batch.put(Table::ResourceSupply, row(&a, 9), at_9.to_bytes().to_vec());
    batch.put(Table::ResourceSupply, row(&c, 2), vec![1, 2, 3]);
    store.commit(&batch).unwrap();
    // Rows without the mark (an index made before them) are not read.
    assert_eq!(supply_at(&store.view(), &a, 9).unwrap(), None);
    let mut mark = Batch::new(10, 10);
    mark.put(Table::Checkpoint, SUPPLY_FROM_GENESIS.to_vec(), Vec::new());
    store.commit(&mark).unwrap();
    assert_eq!(
        supply_at(&store.view(), &a, 4).unwrap(),
        Some(Supply::default())
    );
    assert_eq!(supply_at(&store.view(), &a, 5).unwrap(), Some(at_5));
    assert_eq!(supply_at(&store.view(), &a, 8).unwrap(), Some(at_5));
    assert_eq!(supply_at(&store.view(), &a, 20).unwrap(), Some(at_9));
    // `b` sorts between `a` and `c`: `a`'s rows are not its own.
    assert_eq!(
        supply_at(&store.view(), &b, 20).unwrap(),
        Some(Supply::default())
    );
    assert!(matches!(
        supply_at(&store.view(), &c, 2),
        Err(DataError::Malformed)
    ));
}

#[test]
fn the_three_totals_print_as_the_gateway_does() {
    #![allow(clippy::unwrap_used, reason = "test")]
    let mut details = json!({"type": "FungibleResource"});
    let supply = Supply {
        minted: attos(3) + U256::from(5u64),
        burned: attos(1),
    };
    put_supply(&mut details, supply).unwrap();
    assert_eq!(
        details,
        json!({
            "type": "FungibleResource",
            "total_supply": "2.000000000000000005",
            "total_minted": "3.000000000000000005",
            "total_burned": "1",
        })
    );
    let over = Supply {
        minted: U256::ZERO,
        burned: U256::ONE,
    };
    assert!(matches!(
        put_supply(&mut details, over),
        Err(DataError::Malformed)
    ));
}
