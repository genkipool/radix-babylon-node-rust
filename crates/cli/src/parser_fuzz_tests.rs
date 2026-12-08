//! Fuzzing of what radix-cli reads from the network (plan §4.3): a snapshot manifest and the
//! archive listing it vouches for, the Core API's tip and GitHub's latest-release answer. Valid
//! inputs, mutated byte by byte, never make a parser panic, and whatever a parser accepts keeps
//! its promise (a manifest's archive name has no folder, an accepted listing stays inside
//! `state_manager`). Deterministic (fixed seeds); `RADIXD_FUZZ_CASES` raises the number of cases.

use crate::snapshot_manifest::{foreign_entry, is_sha256, parse_manifest, tip};
use crate::update_check::{parse_latest, version_numbers};

/// xorshift64*: small, fast and the same on every machine.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % (n.max(1) as u64)).unwrap_or(0)
    }
}

fn cases() -> usize {
    std::env::var("RADIXD_FUZZ_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(20_000)
}

/// Pieces an attacker would try: JSON structure, path steps, odd numbers and non-ASCII.
const PIECES: &[&str] = &[
    "\"",
    "{",
    "}",
    "[",
    "]",
    ",",
    ":",
    "/",
    "..",
    "./",
    "\n",
    "\\",
    "\\u0000",
    "null",
    "-1",
    "18446744073709551616",
    "1e309",
    "é",
    "ß",
    "\u{202e}",
    "state_manager",
    "/etc/",
    "a",
    "0",
];

/// One mutation of `text`: a piece inserted, a character deleted or one replaced.
fn mutate(rng: &mut Rng, text: &str) -> String {
    let mut chars: Vec<char> = text.chars().collect();
    let at = rng.below(chars.len() + 1);
    match rng.below(3) {
        0 => {
            let piece = PIECES[rng.below(PIECES.len())];
            chars.splice(at..at, piece.chars());
        }
        1 if at < chars.len() => {
            chars.remove(at);
        }
        _ if at < chars.len() => chars[at] = char::from(b' ' + (rng.next() % 95) as u8),
        _ => {}
    }
    chars.into_iter().collect()
}

/// `rounds` mutations in a row of a seed.
fn mutated(rng: &mut Rng, seed: &str) -> String {
    let mut text = seed.to_owned();
    for _ in 0..=rng.below(6) {
        text = mutate(rng, &text);
    }
    text
}

const MANIFEST: &str = r#"{"format":1,"network":"stokenet","node_version":"v1.4.0.0",
"state_version":42,"state_tree_hash":"ab","created_unix":1,
"archive":{"name":"snapshot-stokenet-42.tar.zst","bytes":10,
"sha256":"0000000000000000000000000000000000000000000000000000000000000000"},
"unpacked_bytes":20,"signed":false}"#;

#[test]
fn an_accepted_manifest_names_one_archive_beside_it_with_a_real_sha256() {
    let mut rng = Rng(0x5eed_0001);
    assert!(parse_manifest(MANIFEST).is_some());
    for _ in 0..cases() {
        let text = mutated(&mut rng, MANIFEST);
        if let Some(m) = parse_manifest(&text) {
            assert!(!m.archive.name.contains('/'), "{text}");
            assert!(is_sha256(&m.archive.sha256), "{text}");
            assert_eq!(m.format, 1);
        }
    }
}

const LISTING: &str = "state_manager/\nstate_manager/000001.sst\nstate_manager/CURRENT\n";

/// Independent of `foreign_entry`: every entry is `state_manager` or below it, with no `..`.
fn stays_inside(listing: &str) -> bool {
    listing.lines().all(|entry| {
        let path = entry.trim_start_matches("./");
        let below =
            path.is_empty() || path == "state_manager" || path.starts_with("state_manager/");
        below && !entry.starts_with('/') && !path.split('/').any(|s| s == "..")
    })
}

#[test]
fn an_accepted_listing_never_leaves_the_database_folder() {
    let mut rng = Rng(0x5eed_0002);
    assert_eq!(foreign_entry(LISTING), None);
    for _ in 0..cases() {
        let listing = mutated(&mut rng, LISTING);
        match foreign_entry(&listing) {
            None => assert!(stays_inside(&listing), "{listing:?}"),
            Some(entry) => assert!(listing.lines().any(|l| l == entry), "{listing:?}"),
        }
    }
}

const TIP: &str = r#"{"current_state_identifier":{"state_version":7,"state_tree_hash":"ff"}}"#;
const LATEST: &str = r#"{"tag_name":"v1.4.0.0","published_at":"2026-09-09T10:00:00Z"}"#;

#[test]
fn the_tip_and_the_latest_release_never_panic_and_keep_their_shape() {
    let mut rng = Rng(0x5eed_0003);
    assert_eq!(tip(TIP), Some((7, "ff".to_owned())));
    assert!(parse_latest(LATEST).is_some());
    for _ in 0..cases() {
        let _ = tip(&mutated(&mut rng, TIP));
        let text = mutated(&mut rng, LATEST);
        if let Some((tag, date)) = parse_latest(&text) {
            assert!(version_numbers(&tag).is_some(), "{text}");
            assert!(date.chars().count() <= 10, "{text}");
        }
    }
}
