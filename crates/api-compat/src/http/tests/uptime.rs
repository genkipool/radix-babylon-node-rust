//! `/statistics/validators/uptime`, against the mainnet Gateway's answers (recorded 2026-12-26),
//! over an index that holds what those answers say of each validator.

use radixd_index_store::{
    SEEDED_AT, UPTIME_FROM, Uptime, UptimeRow, u64_value, uptime_key, uptime_row_of,
};

use super::submit::{Api, TableRow};
use super::tx_stream::old_rounds::first_ones_and;
use super::*;
use crate::http::parse::decode_address;

const ROUTE: &str = "/statistics/validators/uptime";
/// The version and epoch the Gateway was at.
const TIP: (u64, u64) = (580_095_803, 370_334);

/// An epoch, with the proposals made and missed in it.
type Did = (u64, u64, u64);

fn recorded(part: &str) -> Vec<Value> {
    let file: Value = serde_json::from_str(include_str!("uptime.json")).unwrap();
    file[part].as_array().unwrap().clone()
}

fn entity(address: &str) -> NodeId {
    decode_address(address, &NetworkDefinition::mainnet()).unwrap()
}

/// The validators asked about in most requests: the first two have been active, the last never.
fn validators() -> [String; 3] {
    let cases = recorded("old");
    let request: Value = serde_json::from_str(cases[0]["request"].as_str().unwrap()).unwrap();
    [0, 1, 2].map(|n| {
        let address = &request["validator_addresses"][n];
        address.as_str().unwrap().to_owned()
    })
}

/// The rows of a validator active in the `first` epochs, then in every one from 369,000 to
/// 370,333, where it has the `totals` before; between two of the `later` epochs, which the
/// answers tell apart, all it did is put in the last.
fn active(validator: &str, first: &[Did], totals: Uptime, later: &[Did]) -> Vec<TableRow> {
    let validator = entity(validator);
    let mut rows = std::collections::BTreeMap::new();
    let mut sum = Uptime::default();
    let every = (369_000..=370_333).map(|epoch| {
        let did = later.iter().find(|did| did.0 == epoch);
        did.copied().unwrap_or((epoch, 0, 0))
    });
    for (epoch, made, missed) in first.iter().copied().chain(every) {
        if epoch == 369_000 {
            sum = totals;
        }
        rows.entry(uptime_row_of(epoch))
            .or_insert_with(|| UptimeRow::going_on_from(sum))
            .set(epoch, made, missed);
        let epochs = 1;
        sum = sum
            .checked_add(Uptime {
                made,
                missed,
                epochs,
            })
            .unwrap();
    }
    rows.into_iter()
        .map(|(row, did)| {
            let key = uptime_key(&validator.0, row);
            (Table::ValidatorEpoch, key, did.to_bytes())
        })
        .collect()
}

fn round(version: u64, epoch: u64, round: u64, ms: i64) -> TableRow {
    let round = RoundInfo {
        epoch,
        round,
        proposer_timestamp_ms: ms,
    };
    let key = version.to_be_bytes().to_vec();
    (Table::Round, key, round.to_bytes().to_vec())
}

/// What the recorded answers say, with the epochs of the validators from `known` on.
fn rows(known: u64) -> Vec<TableRow> {
    let [second, first, never] = validators();
    let mut rows = vec![
        (Table::Checkpoint, UPTIME_FROM.to_vec(), u64_value(known)),
        round(579_766_109, 370_000, 1, 1_798_157_354_971),
        round(580_093_013, 370_331, 872, 1_798_256_910_191),
        round(TIP.0, TIP.1, 597, 1_798_257_750_169),
    ];
    let xrd = "resource_rdx1tknxxxxxxxxxradxrdxxxxxxxxx009923554798xxxxxxxxxradxrd";
    for address in [xrd, &first, &second, &never] {
        let created = 2u64.to_be_bytes().to_vec();
        rows.push((
            Table::GlobalEntity,
            entity(address).as_bytes().to_vec(),
            created,
        ));
    }
    let vault = "internal_vault_rdx1tq0cymw9r7hxxk6v7hx70ttcu8a2vr7l93tgsuqpns9c4hanvwdtkg";
    let owner = [entity(xrd).as_bytes(), &[64][..]].concat();
    rows.push((Table::Parent, entity(vault).as_bytes().to_vec(), owner));
    let totals = |made, missed, epochs| Uptime {
        made,
        missed,
        epochs,
    };
    rows.extend(active(
        &first,
        &[
            (32_718, 1, 1),
            (32_719, 2, 0),
            (32_720, 2, 0),
            (32_721, 2, 0),
            (32_722, 2, 0),
            (32_723, 2, 0),
        ],
        totals(1_331_860, 2031, 333_473),
        &[
            (369_999, 2999, 0),
            (370_000, 3, 0),
            (370_331, 1151, 0),
            (370_333, 8, 0),
        ],
    ));
    rows.extend(active(
        &second,
        &[
            (32_718, 0, 2),
            (32_719, 0, 2),
            (32_720, 0, 2),
            (32_721, 0, 2),
            (32_722, 0, 2),
            (32_723, 0, 2),
        ],
        totals(906_851, 74_281, 288_863),
        &[
            (369_999, 1989, 1),
            (370_000, 2, 0),
            (370_331, 658, 0),
            (370_333, 4, 0),
        ],
    ));
    rows
}

/// An index with the epochs from `known` on, and the rounds the requests name.
fn api(known: u64) -> Api {
    let mut rows = rows(known);
    rows.extend([
        (Table::Checkpoint, SEEDED_AT.to_vec(), u64_value(0)),
        round(1, 32_717, 0, 0),
        round(2, 32_717, 0, 1_695_882_814_721),
        round(648, 32_718, 3, 1_695_884_716_176),
        round(578_774_374, 369_000, 1, 1_797_857_348_949),
        round(579_765_000, 369_999, 1, 1_798_157_054_000),
    ]);
    Api::over(&rows, TIP, NetworkDefinition::mainnet(), &[])
}

async fn ask(api: &Api, request: &str) -> (u16, Value) {
    api.post(ROUTE, request.to_owned()).await
}

/// `case`'s request is answered as the Gateway did.
async fn same(api: &Api, case: &Value) {
    let request = case["request"].as_str().unwrap();
    let (status, answer) = ask(api, request).await;
    let short: String = request.chars().rev().take(200).collect();
    let short: String = short.chars().rev().collect();
    assert_eq!(status, case["status"], "{short}: {answer}");
    let mut answer = answer;
    answer.as_object_mut().unwrap().remove("trace_id");
    assert_eq!(answer, case["answer"], "{short}");
}

#[tokio::test]
async fn it_answers_and_refuses_as_the_gateway() {
    let api = api(0);
    let cases = recorded("whole");
    assert_eq!(cases.len(), 32);
    for case in &cases {
        same(&api, case).await;
    }
}

/// `from_ledger_state` before the rounds the index keeps: the node tells its epoch.
#[tokio::test]
async fn an_old_start_counts_from_the_epoch_the_gateway_counts_from() {
    let mut rows = rows(0);
    // Two epochs after those recorded; the versions and times are made up.
    rows.extend([
        round(2400, 32_722, 1, 1_695_889_300_000),
        round(2900, 32_723, 1, 1_695_889_900_000),
    ]);
    let (_, api) = first_ones_and(1, false, &rows, TIP);
    let cases = recorded("old");
    assert_eq!(cases.len(), 26);
    for case in &cases {
        same(&api, case).await;
    }
}

/// `body` says it is `from_ledger_state` that cannot be counted from.
fn says_not_counted(status: u16, body: &Value, what: &str) {
    assert_eq!(status, 400, "{what}: {body}");
    let (path, errors) = refusal(body);
    assert_eq!(path, "FromLedgerState", "{what}");
    assert!(
        errors[0].contains("before this index's history"),
        "{what}: {errors:?}"
    );
}

/// With part of the epochs it gives what they tell, and refuses the rest: never a part of a sum.
#[tokio::test]
async fn an_index_with_part_of_the_epochs_refuses_what_takes_the_others() {
    let api = api(369_500);
    let [second, first, never] = validators();
    let both = json!([first, second]);
    let request = |addresses: &Value, from: &Value| {
        json!({
            "validator_addresses": addresses,
            "at_ledger_state": {"state_version": 580_093_013},
            "from_ledger_state": from,
        })
        .to_string()
    };
    let (status, body) = ask(&api, &request(&both, &json!({"epoch": 370_000}))).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["validators"]["items"][0]["proposals_made"], 1151);
    assert_eq!(body["validators"]["items"][1]["proposals_made"], 658);
    for (addresses, from) in [
        (&both, Value::Null),
        (&both, json!({"epoch": 369_000})),
        (&both, json!({"state_version": 1})),
        (&json!([first, never]), json!({"epoch": 370_000})),
    ] {
        let what = from.to_string();
        let (status, body) = ask(&api, &request(addresses, &from)).await;
        says_not_counted(status, &body, &what);
    }
}

/// A start the node has pruned: its epoch is not known, whichever way it is named.
#[tokio::test]
async fn a_start_the_node_has_pruned_is_refused() {
    let (_, api) = first_ones_and(1500, false, &rows(0), TIP);
    let [_, first, _] = validators();
    for (from, counted) in [
        (json!({"state_version": 648}), false),
        (json!({"epoch": 32_718}), false),
        (json!({"timestamp": "2020-01-01T00:00:00Z"}), false),
        (json!({"state_version": 1950}), true),
    ] {
        let request = json!({"validator_addresses": [first], "from_ledger_state": from});
        let (status, body) = ask(&api, &request.to_string()).await;
        if counted {
            assert_eq!(status, 200, "{from}: {body}");
        } else {
            says_not_counted(status, &body, &from.to_string());
        }
    }
}
