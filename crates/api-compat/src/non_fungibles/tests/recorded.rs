use super::*;

/// The recorded non-fungibles answers that fit a page, rebuilt from their own vaults and ids.
#[test]
fn recorded_answers_come_out_the_same() {
    let Some(root) = std::env::var_os("RADIXD_RECORDINGS") else {
        return;
    };
    let mut checked = 0;
    for file in walk(std::path::Path::new(&root)) {
        let name = file.to_string_lossy().into_owned();
        if !name.ends_with("state__entity__page__non-fungibles.jsonl.gz") {
            continue;
        }
        let network = if name.contains("/mainnet/") {
            NetworkDefinition::mainnet()
        } else {
            NetworkDefinition::stokenet()
        };
        for line in gunzip_lines(&file) {
            let record: serde_json::Value = serde_json::from_str(&line).unwrap();
            if rebuild_and_compare(&network, &record) {
                checked += 1;
            }
        }
    }
    assert!(checked > 0, "no recorded page checked");
    println!("recorded non-fungibles answers equal: {checked}");
}

/// The recorded `non-fungible-vaults` and `non-fungible-vault/ids` answers that fit a page,
/// rebuilt from their own vaults and ids.
#[test]
fn recorded_vault_and_id_answers_come_out_the_same() {
    let Some(root) = std::env::var_os("RADIXD_RECORDINGS") else {
        return;
    };
    let (mut vaults, mut ids) = (0, 0);
    for file in walk(std::path::Path::new(&root)) {
        let name = file.to_string_lossy().into_owned();
        let is_vaults = name.ends_with("state__entity__page__non-fungible-vaults.jsonl.gz");
        let is_ids = name.ends_with("state__entity__page__non-fungible-vault__ids.jsonl.gz");
        if !is_vaults && !is_ids {
            continue;
        }
        let network = if name.contains("/mainnet/") {
            NetworkDefinition::mainnet()
        } else {
            NetworkDefinition::stokenet()
        };
        for line in gunzip_lines(&file) {
            let record: serde_json::Value = serde_json::from_str(&line).unwrap();
            if is_vaults && rebuild_vaults(&network, &record) {
                vaults += 1;
            }
            if is_ids && rebuild_ids(&network, &record) {
                ids += 1;
            }
        }
    }
    assert!(vaults > 0 && ids > 0, "no recorded page checked");
    println!("recorded non-fungible-vaults answers equal: {vaults}; vault ids: {ids}");
}
