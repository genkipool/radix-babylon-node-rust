#![allow(clippy::unwrap_used, reason = "test")]

use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{AT_LEAST, Account, Budget, Budgets, LATELY, SWEEP_EVERY, charged_to};
use crate::cost::Work;
use crate::turns::Turns;

const MS: Duration = Duration::from_millis(1);
/// A tenth of a thread, two seconds of it saved up.
const BUDGET: Budget = Budget {
    per_second: Duration::from_millis(100),
    saved: Duration::from_secs(2),
};

fn reads() -> Arc<Turns> {
    Arc::new(Turns::new(1, Work::Reads))
}

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

/// Charges `spent` at `now`, as [`super::Payer::pay`] does at the present time.
fn charge(account: &Account, spent: Duration, now: Instant) {
    for bucket in &account.buckets {
        bucket.spend(Work::Reads, spent, now);
    }
}

#[test]
fn connections_get_a_tenth_of_a_client_s_budget() {
    let part = BUDGET.of_connections();
    assert_eq!((part.per_second, part.saved), (10 * MS, 200 * MS));
}

#[test]
fn a_client_that_spent_its_budget_waits_until_time_gives_some_back() {
    let budgets = Budgets::new(BUDGET, reads());
    let now = Instant::now();
    let client = ip("192.0.2.7");
    let account = budgets.admit(client, now).unwrap();
    // What is left once admitted, all but a nanosecond: still admitted.
    let left = BUDGET.saved.checked_sub(AT_LEAST).unwrap();
    charge(&account, left - Duration::from_nanos(1), now);
    let account = budgets.admit(client, now).unwrap();
    // Admitted with one nanosecond, it owes what admission costs: ten times that to wait.
    let wait = budgets.admit(client, now).unwrap_err();
    assert_eq!(wait, AT_LEAST * 10);
    assert!(
        budgets
            .admit(client, now + wait - Duration::from_nanos(10))
            .is_err()
    );
    assert!(budgets.admit(client, now + wait).is_ok());
    // However large the cost, no more is owed than can be saved.
    charge(&account, Duration::from_secs(3600), now + wait);
    let longest = budgets.admit(client, now + wait).unwrap_err();
    assert_eq!(longest.as_secs(), 20);
    // Idle time saves up to the budget and no more.
    let later = now + Duration::from_secs(1_000_000);
    let account = budgets.admit(client, later).unwrap();
    charge(&account, BUDGET.saved, later);
    assert!(budgets.admit(client, later).is_err());
}

#[test]
fn one_client_does_not_spend_another_s_budget_but_a_network_has_its_own() {
    let budgets = Budgets::new(BUDGET, reads());
    let now = Instant::now();
    let spend = |client: &str| {
        let account = budgets.admit(ip(client), now)?;
        charge(&account, BUDGET.saved, now);
        Ok::<_, Duration>(())
    };
    spend("198.51.100.1").unwrap();
    assert!(budgets.admit(ip("198.51.100.1"), now).is_err());
    for n in 2..=4 {
        spend(&format!("198.51.100.{n}")).unwrap();
    }
    // Four clients' worth is spent: the network's fifth waits, though it asked nothing yet.
    assert!(budgets.admit(ip("198.51.100.5"), now).is_err());
    assert!(budgets.admit(ip("203.0.113.5"), now).is_ok());
}

#[test]
fn an_address_is_charged_with_its_subscriber_and_its_network() {
    let of = |text: &str| charged_to(ip(text));
    assert_eq!(
        of("192.0.2.7"),
        [(ip("192.0.2.7"), 32), (ip("192.0.2.0"), 24)]
    );
    assert_eq!(of("::ffff:192.0.2.7"), of("192.0.2.7"));
    assert_eq!(
        of("2001:db8:1:2:3:4:5:6"),
        [(ip("2001:db8:1:2::"), 64), (ip("2001:db8:1::"), 48)]
    );
    // The first /64 of a network has the network's own bits: two names all the same.
    assert_ne!(of("2001:db8:1::9")[0], of("2001:db8:1::9")[1]);
}

#[test]
fn a_full_table_forgets_idle_clients_and_then_shares_one_budget() {
    let budgets = Budgets::keeping(BUDGET, reads(), 4);
    let now = Instant::now();
    let kept = budgets.admit(ip("2001:db8:0::1"), now).unwrap();
    drop(budgets.admit(ip("2001:db8:1::1"), now).unwrap());
    let count = || budgets.table.lock().unwrap().buckets.len();
    assert_eq!(count(), 4);
    // Nobody is idle yet (admission is still owed): the next two share a budget.
    let shared = budgets.admit(ip("2001:db8:2::1"), now).unwrap();
    charge(&shared, BUDGET.saved * 4, now);
    assert!(budgets.admit(ip("2001:db8:3::1"), now).is_err());
    assert_eq!(count(), 4);
    // Filled again, the one with no request in hand is forgotten; the sweep waits its time.
    let soon = now + SWEEP_EVERY - MS;
    assert!(budgets.admit(ip("2001:db8:3::1"), soon).is_err());
    assert_eq!(count(), 4);
    assert!(
        budgets
            .admit(ip("2001:db8:3::1"), now + SWEEP_EVERY)
            .is_ok()
    );
    let table = budgets.table.lock().unwrap();
    let known = |text: &str| table.buckets.contains_key(&charged_to(ip(text))[0]);
    assert!(known("2001:db8:0::1") && known("2001:db8:3::1") && !known("2001:db8:1::1"));
    drop(table);
    drop(kept);
}

#[test]
fn what_a_client_spent_lately_fades_and_is_at_least_its_share_of_its_network_s() {
    let budgets = Budgets::new(BUDGET, reads());
    let now = Instant::now();
    let account = budgets.admit(ip("192.0.2.7"), now).unwrap();
    let neighbour = budgets.admit(ip("192.0.2.8"), now).unwrap();
    let far = budgets.admit(ip("198.51.100.1"), now).unwrap();
    charge(&account, 800 * MS, now);
    let lately = |of: &Account, at: Instant| {
        let [own, network] = &of.buckets;
        let parts = [own, network].map(|b| b.lately(Work::Reads, BUDGET, at));
        parts.map(|part| u64::try_from(part.as_millis()).unwrap())
    };
    // A network has four clients' budgets.
    assert_eq!(lately(&account, now), [800, 200]);
    assert_eq!(lately(&neighbour, now), [0, 200]);
    assert_eq!(lately(&far, now), [0, 0]);
    let later = now + LATELY;
    assert_eq!(lately(&account, later), [294, 73]);
    assert_eq!(lately(&account, later + LATELY * 10), [0, 0]);
}

/// With 256 networks at 8 turns, each gets as little of the node as someone who only reads costs
/// the index: compared together, neither would go first.
#[test]
fn what_is_spent_on_one_kind_of_work_does_not_put_a_client_behind_at_another() {
    let budgets = Budgets::new(BUDGET, reads());
    let now = Instant::now();
    let account = budgets.admit(ip("192.0.2.7"), now).unwrap();
    for bucket in &account.buckets {
        bucket.spend(Work::Transactions, 800 * MS, now);
    }
    let lately = |work| account.buckets[0].lately(work, BUDGET, now);
    assert_eq!(lately(Work::Transactions), 800 * MS);
    for other in [
        Work::Reads,
        Work::Previews,
        Work::Submissions,
        Work::Lookups,
    ] {
        assert_eq!(lately(other), Duration::ZERO, "{other:?}");
    }
    // All of it is of the one budget.
    let left = account.buckets[0].filled(now).left;
    assert_eq!(left, super::nanos(BUDGET.saved - 800 * MS - AT_LEAST));
}
