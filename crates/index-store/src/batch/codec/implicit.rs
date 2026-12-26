//! The rows of what the implicit badges stand for.

use super::leading_version;

/// What an implicit badge stands for, as `ImplicitBadge` holds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StandsFor<'a> {
    /// A signer's key, a global entity or a package: its bytes (the badge's resource tells which).
    Whole(&'a [u8]),
    /// A blueprint: its package and its name.
    Blueprint([u8; 30], &'a str),
}

/// An `ImplicitBadge` key: the badge's resource (30) ‖ its id's bytes.
#[must_use]
pub fn implicit_badge_key(resource: &[u8], id: &[u8]) -> Vec<u8> {
    [resource, id].concat()
}

/// An `ImplicitBadge` value: first seen (8, big-endian) ‖ 0 ‖ the bytes, or ‖ 1 ‖ package (30) ‖
/// blueprint name.
#[must_use]
pub fn implicit_badge_value(first_seen: u64, stands_for: StandsFor<'_>) -> Vec<u8> {
    let first_seen = first_seen.to_be_bytes();
    match stands_for {
        StandsFor::Whole(bytes) => [&first_seen, &[0][..], bytes].concat(),
        StandsFor::Blueprint(package, name) => {
            [&first_seen, &[1][..], &package, name.as_bytes()].concat()
        }
    }
}

/// An `ImplicitBadge` value back; `None` when malformed.
#[must_use]
pub fn decode_implicit_badge(value: &[u8]) -> Option<(u64, StandsFor<'_>)> {
    let (first_seen, rest) = leading_version(value)?;
    let (kind, rest) = rest.split_first()?;
    let stands_for = match kind {
        0 => StandsFor::Whole(rest),
        1 => {
            let (package, name) = super::head::<30>(rest)?;
            StandsFor::Blueprint(package, std::str::from_utf8(name).ok()?)
        }
        _ => return None,
    };
    Some((first_seen, stands_for))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_badge_stands_for_reads_back_and_nothing_else_does() {
        let whole = implicit_badge_value(7, StandsFor::Whole(&[1, 2]));
        assert_eq!(
            decode_implicit_badge(&whole),
            Some((7, StandsFor::Whole(&[1, 2])))
        );
        let blueprint = implicit_badge_value(9, StandsFor::Blueprint([3; 30], "Faucet"));
        assert_eq!(
            decode_implicit_badge(&blueprint),
            Some((9, StandsFor::Blueprint([3; 30], "Faucet")))
        );
        let mut unknown = whole.clone();
        unknown[8] = 2;
        let mut no_text = blueprint.clone();
        no_text[8 + 1 + 30] = 0xff;
        for bad in [&unknown, &no_text, &whole[..8], &blueprint[..20]] {
            assert_eq!(decode_implicit_badge(bad), None);
        }
        assert_eq!(
            implicit_badge_key(&[1; 30], &[2]),
            [&[1; 30][..], &[2]].concat()
        );
    }
}
