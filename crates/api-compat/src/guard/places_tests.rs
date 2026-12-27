#![allow(clippy::unwrap_used, reason = "tests")]

use std::time::Duration;

use super::{Place, Places};

const ANY: usize = usize::MAX;

fn take(places: &Places, client: &str) -> Place {
    places.take(client.parse().unwrap(), ANY).unwrap()
}

/// Whether the connection was asked to leave.
fn leaves(place: &Place) -> bool {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let leave = place.leave();
    let asked = async { tokio::time::timeout(Duration::from_millis(1), leave.notified()).await };
    runtime.block_on(asked).is_ok()
}

#[test]
fn a_client_gets_its_share_and_a_place_given_back_is_free() {
    let places = Places::default();
    let client = "198.51.100.4".parse().unwrap();
    let first = places.take(client, 2).unwrap();
    let _second = places.take(client, 2).unwrap();
    assert!(places.take(client, 2).is_none());
    let _neighbour = places.take("198.51.100.5".parse().unwrap(), 2).unwrap();
    drop(first);
    let third = places.take(client, 2);
    assert!(third.is_some());
    assert!(places.take(client, 2).is_none());
}

#[test]
fn the_oldest_of_the_greediest_client_of_the_greediest_network_leaves() {
    let places = Places::default();
    let quiet = take(&places, "203.0.113.1");
    let neighbour = take(&places, "198.51.100.1");
    let oldest = take(&places, "198.51.100.2");
    let newer = take(&places, "198.51.100.2");
    let newcomer = take(&places, "192.0.2.1");
    assert!(places.make_room(Some(&newcomer)));
    assert!(leaves(&oldest));
    for stays in [&quiet, &neighbour, &newer, &newcomer] {
        assert!(!leaves(stays));
    }
    // It gave its place back when it was asked to leave, and not again when it ends.
    drop(oldest);
    let table = places.table();
    let held: usize = table.networks.values().map(|held| held.len()).sum();
    assert_eq!(held, 4);
}

#[test]
fn nobody_leaves_for_a_network_that_has_as_much_nor_loses_its_only_connection() {
    let places = Places::default();
    let one = take(&places, "203.0.113.1");
    let other = take(&places, "2001:db8:1::1");
    let newcomer = take(&places, "192.0.2.1");
    assert!(!places.make_room(Some(&newcomer)));
    // Nor for a connection that counts for nobody.
    assert!(!places.make_room(None));
    // An IPv6 /48 is one network, whatever its /64.
    let more = take(&places, "2001:db8:1:7::1");
    let second = take(&places, "192.0.2.9");
    assert!(!places.make_room(Some(&second)));
    drop(second);
    assert!(places.make_room(None));
    assert!(leaves(&other) != leaves(&more));
    assert!(!leaves(&one) && !leaves(&newcomer));
}
