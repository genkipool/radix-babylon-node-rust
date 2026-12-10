//! Lists the packages an index holds blueprint touches for, to sample them: one line per
//! package, `<package> <touches> <versions> <first version> <last version>`.
//! `package_lab <index> <stokenet|mainnet>` (opens the index: stop anything else using it).
#![allow(clippy::print_stdout, reason = "a lab tool reports on stdout")]

use radix_common::address::AddressBech32Encoder;
use radix_common::network::NetworkDefinition;
use radixd_index_store::{Store, Table};

/// A package address's length in a touch key, before the version and the place.
const PACKAGE_LEN: usize = 30;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let [_, index, network] = args.as_slice() else {
        return Err("usage: package_lab <index> <stokenet|mainnet>".into());
    };
    let network = match network.as_str() {
        "mainnet" => NetworkDefinition::mainnet(),
        "stokenet" => NetworkDefinition::stokenet(),
        other => return Err(format!("unknown network {other}")),
    };
    let enc = AddressBech32Encoder::new(&network);
    let store = Store::open(std::path::Path::new(index), false).map_err(|e| format!("{e:?}"))?;
    let rows = store
        .scan_prefix(Table::PackageBlueprintTouch, &[])
        .map_err(|e| format!("{e:?}"))?;
    // Keys are sorted, so one package's touches are adjacent, oldest first.
    let mut current: Option<(Vec<u8>, usize, Vec<u64>)> = None;
    let flush = |entry: &(Vec<u8>, usize, Vec<u64>)| -> Result<(), String> {
        let (package, touches, versions) = entry;
        println!(
            "{} {touches} {} {} {}",
            enc.encode(package).map_err(|e| format!("{e:?}"))?,
            versions.len(),
            versions.first().copied().unwrap_or(0),
            versions.last().copied().unwrap_or(0)
        );
        Ok(())
    };
    for (key, _) in rows {
        let (package, rest) = key
            .split_at_checked(PACKAGE_LEN)
            .ok_or("a short touch key")?;
        let version = rest
            .get(..8)
            .and_then(|b| b.try_into().ok())
            .map(u64::from_be_bytes)
            .ok_or("a short touch key")?;
        match &mut current {
            Some((p, touches, versions)) if p.as_slice() == package => {
                *touches += 1;
                if versions.last() != Some(&version) {
                    versions.push(version);
                }
            }
            _ => {
                if let Some(entry) = &current {
                    flush(entry)?;
                }
                current = Some((package.to_vec(), 1, vec![version]));
            }
        }
    }
    if let Some(entry) = &current {
        flush(entry)?;
    }
    Ok(())
}
