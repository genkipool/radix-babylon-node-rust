#![allow(clippy::unwrap_used, reason = "tests")]

use radix_common::constants::{ACCESS_CONTROLLER_PACKAGE, XRD};
use radix_common::network::NetworkDefinition;
use radix_common::prelude::{EntityType, scrypto_decode, scrypto_encode};
use radix_engine_interface::blueprints::access_controller::RuleSet;
use radixd_ledger_types::test_support::test_node as node;

use super::super::state_json::native_state;
use super::super::tests::{field_row, network_of, records};
use super::*;

/// The records of `access-controllers.jsonl.zst`.
pub(in super::super) fn controller_records() -> Vec<Value> {
    records("access-controllers.jsonl.zst")
}

/// 100 states of real access controllers, each its substate in a node and the Gateway's JSON:
/// both versions, with and without a delay, a fee vault, a lock, and recoveries, timed or not.
#[test]
fn real_states_are_written_as_the_gateway_does() {
    let (mut checked, mut recoveries, mut timed, mut fees, mut locked) = (0, 0, 0, 0, 0);
    for record in controller_records() {
        let Some(substate) = record.get("substate") else {
            continue;
        };
        let row = hex::decode(substate.as_str().unwrap()).unwrap();
        let enc = AddressBech32Encoder::new(&network_of(&record));
        let ours = native_state(&enc, ACCESS_CONTROLLER_PACKAGE, "AccessController", &row);
        let want = &record["state"];
        assert_eq!(ours.unwrap().as_ref(), Some(want), "{}", record["version"]);
        let recovery = &want["recovery_role_recovery_attempt"];
        checked += 1;
        recoveries += usize::from(!recovery.is_null());
        timed += usize::from(!recovery["allow_timed_recovery_after"].is_null());
        fees += usize::from(!want["xrd_fee_vault"].is_null());
        locked += usize::from(want["is_primary_role_locked"] == true);
    }
    assert_eq!(
        (checked, recoveries, timed, fees, locked),
        (100, 18, 3, 3, 4)
    );
}

fn idle() -> AccessControllerState {
    AccessControllerState {
        controlled_asset: Own(node(EntityType::InternalFungibleVault, 1)),
        xrd_fee_vault: None,
        timed_recovery_delay_in_minutes: None,
        recovery_badge: XRD,
        state: (
            Locking::Unlocked,
            PrimaryRecovery::NoAttempt,
            Withdraw::NoAttempt,
            RoleRecovery::NoAttempt,
            Withdraw::NoAttempt,
        ),
    }
}

fn written(state: &AccessControllerState) -> Value {
    let enc = AddressBech32Encoder::new(&NetworkDefinition::mainnet());
    access_controller_json(&enc, state).unwrap()
}

/// What no recorded state has: a recovery by the primary role, and a badge's withdrawal by each
/// role.
#[test]
fn each_attempt_is_told_in_its_own_field() {
    let proposal = |minutes| RecoveryProposal {
        rule_set: RuleSet {
            primary_role: AccessRule::AllowAll,
            recovery_role: AccessRule::DenyAll,
            confirmation_role: AccessRule::AllowAll,
        },
        timed_recovery_delay_in_minutes: minutes,
    };
    let mut state = idle();
    let none = written(&state);
    state.state.1 = PrimaryRecovery::Attempt(Box::new(proposal(Some(u32::MAX))));
    let mut want = none.clone();
    want["primary_role_recovery_attempt"] = json!({"recovery_proposal": {
        "primary_role": {"type": "AllowAll"},
        "recovery_role": {"type": "DenyAll"},
        "confirmation_role": {"type": "AllowAll"},
        "timed_recovery_delay_minutes": 4_294_967_295_u32,
    }});
    assert_eq!(written(&state), want);

    for (field, change) in [
        (
            "has_primary_role_badge_withdraw_attempt",
            (|s| s.state.2 = Withdraw::Attempt) as fn(&mut AccessControllerState),
        ),
        ("has_recovery_role_badge_withdraw_attempt", |s| {
            s.state.4 = Withdraw::Attempt;
        }),
        ("is_primary_role_locked", |s| s.state.0 = Locking::Locked),
    ] {
        let mut state = idle();
        change(&mut state);
        let mut want = none.clone();
        assert_eq!(want[field], false);
        want[field] = json!(true);
        assert_eq!(written(&state), want, "{field}");
    }
}

/// The Gateway's SDK does not write a delay of zero.
#[test]
fn a_delay_of_no_minutes_is_left_out() {
    let mut state = idle();
    let none = written(&state);
    state.timed_recovery_delay_in_minutes = Some(0);
    assert_eq!(written(&state), none);
    state.timed_recovery_delay_in_minutes = Some(1);
    assert_eq!(written(&state)["timed_recovery_delay_minutes"], 1);
}

#[test]
fn an_instant_has_a_date_from_1583_to_9999() {
    for (seconds, date) in [
        (i64::MIN, None),
        (-12_212_553_601, None),
        (-12_212_553_600, Some("1583-01-01T00:00:00Z")),
        (1_796_813_460, Some("2026-12-09T10:51:00Z")),
        (253_402_300_799, Some("9999-12-31T23:59:59Z")),
        (253_402_300_800, None),
        (i64::MAX, None),
    ] {
        assert_eq!(
            instant_json(Instant::new(seconds)),
            json!({"unix_timestamp_seconds": seconds.to_string(), "date_time": date})
        );
    }
}

/// `row` with its state's version set to `version`.
fn with_version(row: &[u8], version: u8) -> Vec<u8> {
    with_state(row, |state| {
        let ScryptoValue::Enum { discriminator, .. } = state else {
            panic!()
        };
        *discriminator = version;
    })
}

#[test]
fn a_state_of_another_shape_or_version_is_refused() {
    let row = field_row(&idle());
    assert_eq!(
        access_controller_state(&with_version(&row, 1)),
        Some(idle())
    );
    // The second version's fields under the first's number, and a third version.
    assert_eq!(access_controller_state(&with_version(&row, 0)), None);
    assert_eq!(access_controller_state(&with_version(&row, 2)), None);
    // No fields at all, and no substate.
    let empty = field_row(&ScryptoValue::Tuple { fields: vec![] });
    assert_eq!(access_controller_state(&empty), None);
    assert_eq!(access_controller_state(&with_version(&empty, 1)), None);
    assert_eq!(access_controller_state(&[]), None);
}

/// `row` with its state changed by `change`.
fn with_state(row: &[u8], change: impl FnOnce(&mut ScryptoValue)) -> Vec<u8> {
    let mut value: ScryptoValue = scrypto_decode(row).unwrap();
    let ScryptoValue::Enum { fields, .. } = &mut value else {
        panic!()
    };
    let ScryptoValue::Tuple { fields } = &mut fields[0] else {
        panic!()
    };
    change(&mut fields[0]);
    scrypto_encode(&value).unwrap()
}

#[test]
fn a_state_without_a_version_or_with_two_values_is_refused() {
    let row = field_row(&idle());
    let bare = with_state(&row, |state| *state = ScryptoValue::U8 { value: 1 });
    assert_eq!(access_controller_state(&bare), None);
    let two = with_state(&row, |state| {
        let ScryptoValue::Enum { fields, .. } = state else {
            panic!()
        };
        fields.push(ScryptoValue::U8 { value: 1 });
    });
    assert_eq!(access_controller_state(&two), None);
    let not_fields = with_state(&row, |state| {
        *state = ScryptoValue::Enum {
            discriminator: 1,
            fields: vec![ScryptoValue::U8 { value: 1 }],
        };
    });
    assert_eq!(access_controller_state(&not_fields), None);
}
