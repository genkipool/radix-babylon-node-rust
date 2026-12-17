use serde_json::json;

use super::*;

/// Real mainnet proofs of each kind `/stream/proofs` gives, with the epoch proofs announcing the
/// sets that sign them (`proof-kinds` in the corpus).
fn kinds() -> serde_json::Value {
    serde_json::from_slice(&radixd_testdata::read(radixd_testdata::mainnet("proof-kinds")).unwrap())
        .unwrap()
}

/// A proof inside an epoch (no next set), the proof that starts a protocol update (its next
/// protocol version is signed too) and a protocol update's own proof, which no validator signs.
#[test]
fn every_kind_of_real_proof_checks_as_the_node_signs_it() {
    let k = kinds();
    let set = announced_set(&k["ordinary_set"]).unwrap();
    let ordinary = check_proof(&k["ordinary"], &set).unwrap();
    assert_eq!(
        (ordinary.epoch, ordinary.state_version, ordinary.next),
        (32_816, 124_487, None)
    );
    assert_eq!(announced_set(&k["ordinary"]), Err(ProofError::NotSigned));

    let set = announced_set(&k["update_set"]).unwrap();
    let update = check_proof(&k["update"], &set).unwrap();
    assert_eq!((update.epoch, update.state_version), (70_574, 45_746_675));
    let mut renamed = k["update"].clone();
    renamed["ledger_header"]["next_protocol_version"] = json!("bottlenose");
    assert!(matches!(
        check_proof(&renamed, &set),
        Err(ProofError::BadSignature { .. })
    ));
    assert_eq!(
        check_proof(&k["execution"], &set),
        Err(ProofError::NotSigned)
    );
    assert_eq!(
        check_proof(&k["ordinary"], &set),
        Err(ProofError::WrongEpoch {
            set: 70_574,
            proof: 32_816
        })
    );
}

/// A real proof changed (simulated): too few signers, one signer counted twice, a signature or a
/// key of the wrong length, and a next set with a key that is not hex.
#[test]
fn a_changed_real_proof_is_refused() {
    let k = kinds();
    let set = announced_set(&k["ordinary_set"]).unwrap();
    let proof = &k["ordinary"];
    let signatures = proof["origin"]["timestamped_signatures"]
        .as_array()
        .unwrap();
    let with = |list: serde_json::Value| {
        let mut p = proof.clone();
        p["origin"]["timestamped_signatures"] = list;
        check_proof(&p, &set)
    };
    let first = &signatures[0];
    let power = set
        .validators
        .iter()
        .find(|v| v.address == first["validator_address"].as_str().unwrap())
        .unwrap()
        .power;
    let needed = quorum(set.validators.iter().map(|v| v.power).sum());
    assert_eq!(
        with(json!([first])),
        Err(ProofError::NoQuorum {
            signed: power,
            needed
        })
    );
    assert_eq!(
        with(json!(vec![first; signatures.len()])),
        Err(ProofError::NoQuorum {
            signed: power,
            needed
        })
    );
    let mut short = first.clone();
    short["signature"]["signature_hex"] = json!("00");
    assert_eq!(
        with(json!([short])),
        Err(ProofError::Malformed("signature".into()))
    );
    let mut key = first.clone();
    key["validator_key"]["key_hex"] = json!("02");
    assert_eq!(
        with(json!([key])),
        Err(ProofError::Malformed("key length".into()))
    );
    let mut bad_next = k["ordinary_set"].clone();
    bad_next["ledger_header"]["next_epoch"]["validators"][0]["key"]["key_hex"] = json!("zz");
    assert!(matches!(
        announced_set(&bad_next),
        Err(ProofError::Malformed(_))
    ));
}
