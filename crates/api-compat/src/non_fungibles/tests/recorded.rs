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
        let (v, i) = vault_and_id_pages(&network, gunzip_lines(&file).iter().map(String::as_str));
        (vaults, ids) = (vaults + v, ids + i);
    }
    assert!(vaults > 0 && ids > 0, "no recorded page checked");
    println!("recorded non-fungible-vaults answers equal: {vaults}; vault ids: {ids}");
}

/// The same from the mainnet answers kept in the repository
/// (`testdata/gateway-mainnet/non-fungible-vault-pages.jsonl.zst`): every one of them fits a
/// page, so every one is rebuilt.
#[test]
fn kept_mainnet_vault_and_id_answers_come_out_the_same() {
    let kept = radixd_testdata::read(
        radixd_testdata::mainnet_dir()
            .join("../gateway-mainnet/non-fungible-vault-pages.jsonl.zst"),
    )
    .unwrap();
    let text = String::from_utf8(kept).unwrap();
    assert_eq!(
        vault_and_id_pages(&NetworkDefinition::mainnet(), text.lines()),
        (228, 228)
    );
}

/// Rebuilds each record of either route; gives how many of each came out the same.
fn vault_and_id_pages<'a>(
    network: &NetworkDefinition,
    lines: impl Iterator<Item = &'a str>,
) -> (usize, usize) {
    let (mut vaults, mut ids) = (0, 0);
    for line in lines {
        let record: serde_json::Value = serde_json::from_str(line).unwrap();
        let route = record["route"].as_str().unwrap_or_default();
        if route.ends_with("/non-fungible-vaults") && rebuild_vaults(network, &record) {
            vaults += 1;
        }
        if route.ends_with("/non-fungible-vault/ids") && rebuild_ids(network, &record) {
            ids += 1;
        }
    }
    (vaults, ids)
}
