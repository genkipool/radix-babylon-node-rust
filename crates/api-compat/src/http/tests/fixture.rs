//! What several routes' tests share: made-up rows over the [`index`] fixture, and the entities and
//! cases of the recorded answers.

use super::*;
use crate::http::parse::decode_address;

pub(super) type Row = (Table, Vec<u8>, Vec<u8>);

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
pub(super) fn answers(rows: Vec<Row>, asked: Vec<(&'static str, Value)>) -> Vec<(u16, Value)> {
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
