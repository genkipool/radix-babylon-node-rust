//! Takes out of a text what could identify a machine or a person before an operator shares it
//! (`doctor --report`): IP addresses, e-mail addresses, Radix addresses and
//! keys, long hexadecimal identifiers (keys, hashes, iroh `EndpointId`s), shortened node names
//! (`no...ag74n78x4`), home directories and the machine's own name. Loopback, unspecified and
//! documentation addresses stay: they say how the node is set up, not who runs it.

/// Characters a token is made of; everything else separates tokens and is kept as is.
fn in_token(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '_' | '-' | '@' | '%' | '+' | '[' | ']')
}

/// Radix bech32m address prefixes (`account_tdx_2_1…`, `validator_rdx1…`…).
const ADDRESS_PREFIXES: &[&str] = &[
    "account_",
    "validator_",
    "node_",
    "resource_",
    "component_",
    "package_",
    "pool_",
    "accesscontroller_",
    "identity_",
    "internal_",
    "locker_",
    "txid_",
    "intent_",
    "subtxid_",
    "notarizedtransaction_",
    "ledgertransaction_",
];

/// Whether `s` is a dotted IPv4 address.
fn ipv4(s: &str) -> Option<[u8; 4]> {
    let mut out = [0u8; 4];
    let mut parts = s.split('.');
    for slot in &mut out {
        let p = parts.next()?;
        if p.is_empty() || p.len() > 3 || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *slot = p.parse().ok()?;
    }
    parts.next().is_none().then_some(out)
}

/// IPv4 addresses that may stay: loopback, unspecified, broadcast and documentation ranges.
fn ipv4_kept(a: [u8; 4]) -> bool {
    matches!(
        a,
        [127, ..]
            | [0, 0, 0, 0]
            | [255, 255, 255, 255]
            | [192, 0, 2, _]
            | [198, 51, 100, _]
            | [203, 0, 113, _]
    )
}

/// An IPv6 address without its brackets and its zone (`fe80::1%eth0`).
fn without_zone(s: &str) -> &str {
    let s = s.trim_matches(['[', ']']);
    s.split_once('%').map_or(s, |(address, _)| address)
}

/// Whether `s` reads as an IPv6 address (not a time such as `12:34:56`).
fn ipv6(s: &str) -> bool {
    let s = without_zone(s);
    let colons = s.matches(':').count();
    let hex = s
        .chars()
        .all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.');
    hex && (colons >= 7 || (colons >= 2 && s.contains("::")))
}

fn ipv6_kept(s: &str) -> bool {
    let s = without_zone(s).to_ascii_lowercase();
    s == "::" || s == "::1" || s.starts_with("2001:db8:")
}

/// What one token becomes; `None` when it stays.
fn replace_token(token: &str) -> Option<String> {
    // `[v6]:port`: the bracketed host is the address.
    if let Some(inner) = token.strip_prefix('[')
        && let Some((host, rest)) = inner.split_once(']')
        && ipv6(host)
    {
        return (!ipv6_kept(host)).then(|| format!("<ip>{rest}"));
    }
    // Trailing punctuation, and a closing bracket without its opening one, are not part of what
    // the token names.
    let trim: &[char] = if token.contains('[') {
        &['.', ':', ',']
    } else {
        &['.', ':', ',', ']']
    };
    let core = token.trim_end_matches(trim);
    let tail = &token[core.len()..];
    let lower = core.to_ascii_lowercase();
    if let Some((user, domain)) = core.split_once('@')
        && !user.is_empty()
        && domain.contains('.')
    {
        return Some(format!("<email>{tail}"));
    }
    // An IPv4 address, maybe with a port.
    let (host, port) = core.rsplit_once(':').map_or((core, ""), |(h, p)| {
        if p.bytes().all(|b| b.is_ascii_digit()) && !p.is_empty() && ipv4(h).is_some() {
            (h, &core[h.len()..])
        } else {
            (core, "")
        }
    });
    if let Some(a) = ipv4(host) {
        return (!ipv4_kept(a)).then(|| format!("<ip>{port}{tail}"));
    }
    if ipv6(core) {
        return (!ipv6_kept(core)).then(|| format!("<ip>{tail}"));
    }
    // `tcp:192.0.2.1:30000`: a word, then what may name something.
    if let Some((word, rest)) = core.split_once(':')
        && !word.is_empty()
        && word.bytes().all(|b| b.is_ascii_alphabetic())
        && let Some(redacted) = replace_token(rest)
    {
        return Some(format!("{word}:{redacted}{tail}"));
    }
    if ADDRESS_PREFIXES.iter().any(|p| lower.starts_with(p)) && core.len() >= 20 {
        return Some(format!("<address>{tail}"));
    }
    let hex_run = core
        .split(|c: char| !c.is_ascii_hexdigit())
        .map(str::len)
        .max()
        .unwrap_or(0);
    if hex_run >= 32 {
        return Some(format!("<id>{tail}"));
    }
    // A shortened node name, as the node's thread names print it: `no...ag74n78x4`.
    if let Some((a, b)) = core.split_once("...")
        && !a.is_empty()
        && b.len() >= 4
        && b.chars().all(|c| c.is_ascii_alphanumeric())
    {
        return Some(format!("<id>{tail}"));
    }
    None
}

/// The home directory's owner in `/home/<user>/…`.
fn redact_homes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("/home/") {
        out.push_str(&rest[..i + "/home/".len()]);
        rest = &rest[i + "/home/".len()..];
        let end = rest.find(['/', ' ', '\n', '"', '\'']).unwrap_or(rest.len());
        if end > 0 {
            out.push_str("<user>");
            rest = &rest[end..];
        }
    }
    out.push_str(rest);
    out
}

/// The text with what identifies a machine or a person replaced by `<ip>`, `<email>`,
/// `<address>`, `<id>`, `<user>` and `<host>`. `host` is the machine's own name.
#[must_use]
pub(crate) fn redact(text: &str, host: &str) -> String {
    let text = redact_homes(text);
    let mut out = String::with_capacity(text.len());
    let mut token = String::new();
    let flush = |token: &mut String, out: &mut String| {
        if !token.is_empty() {
            let host_named = host.len() >= 3 && token.eq_ignore_ascii_case(host);
            match replace_token(token) {
                Some(r) => out.push_str(&r),
                None if host_named => out.push_str("<host>"),
                None => out.push_str(token),
            }
            token.clear();
        }
    };
    for c in text.chars() {
        if in_token(c) {
            token.push(c);
        } else {
            flush(&mut token, &mut out);
            out.push(c);
        }
    }
    flush(&mut token, &mut out);
    out
}

#[cfg(test)]
#[path = "redact_tests.rs"]
mod tests;
