#![allow(clippy::unwrap_used, reason = "tests")]

use super::*;

#[test]
fn an_events_type_may_be_well_known() {
    let event = |kind: &str, id: u64| {
        json!({"type": {"type_reference": {"full_type_id": {
            "entity_address": "e", "schema_hash": "h",
            "local_type_id": {"kind": kind, "id": id},
        }}}})
    };
    let known = event("WellKnown", 12);
    let known = EventType::of(&known).unwrap();
    assert_eq!(known.id, LocalTypeId::WellKnown(WellKnownTypeId::of(12)));
    assert_eq!(
        known.definition(),
        json!({"kind": "WellKnown", "well_known_type_id": 12})
    );
    let local = event("SchemaLocal", 300);
    assert_eq!(
        EventType::of(&local).unwrap().definition(),
        json!({
            "kind": "SchemaLocal",
            "local_type_id": 300,
            "entity": "e",
            "schema_hash_hex": "h",
        })
    );
    for bad in [event("WellKnown", 300), event("Other", 1), json!({})] {
        assert!(EventType::of(&bad).is_err(), "{bad}");
    }
}
