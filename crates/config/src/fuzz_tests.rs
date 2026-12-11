//! Fuzzing of `radixd.toml` (plan F1-6): mutated files, odd environment overrides and edits never
//! make the checker panic; a syntax error points inside the file; an edit `set_key` accepts
//! always leaves a file that checks again. Deterministic (fixed seeds); `RADIXD_FUZZ_CASES`
//! raises the number of cases.

use super::*;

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
    fn pick<'a>(&mut self, of: &[&'a str]) -> &'a str {
        of[self.below(of.len())]
    }
}

fn cases() -> usize {
    std::env::var("RADIXD_FUZZ_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(20_000)
}

const FULL: &str = "schema_version = 1
network = \"mainnet\"
node_type = \"validator\"
public_http = false

[index]
enabled = true

[iroh]
serve = \"private\"

[java]
dist_dir = \"/srv/radixd/dist/v1.4.0.0\"
config_file = \"/srv/radixd/node.config\"
environment_file = \"/srv/radixd/environment\"
health_url = \"http://127.0.0.1:3334/system/health\"
stop_grace_seconds = 60
keystore_password_prompt = true

[admin]
socket = \"/run/radixd/admin.sock\"

[metrics]
enabled = true
bind = \"127.0.0.1:3338\"
";

const VALUES: &[&str] = &[
    "1",
    "0",
    "-1",
    "18446744073709551616",
    "1e309",
    "nan",
    "inf",
    "true",
    "\"\"",
    "\"x\"",
    "[]",
    "[1, \"a\"]",
    "{}",
    "{ a = 1 }",
    "\"\\u0000\"",
    "\"\u{1f512}\"",
    "1979-05-27T07:32:00Z",
    "'''\nmulti\n'''",
    "\"0.0.0.0:3338\"",
    "\"[::]:1\"",
    "\"validator\"",
    "\"stokenet\"",
    "",
];

const KEYS: &[&str] = &[
    "schema_version",
    "network",
    "node_type",
    "public_http",
    "index.enabled",
    "index.start",
    "iroh.serve",
    "java.dist_dir",
    "java.stop_grace_seconds",
    "java.keystore_password_prompt",
    "java.keystore_password_credential",
    "metrics.bind",
    "metrics.enabled",
    "admin.socket",
    "snapshots.enabled",
    "archive.destinations",
    "nope",
    "java.nope",
    "java",
    "metrics.bind.x",
    "",
    ".",
    "a..b",
];

fn mutate(rng: &mut Rng) -> String {
    let mut lines: Vec<String> = FULL.lines().map(str::to_owned).collect();
    for _ in 0..=rng.below(3) {
        let at = rng.below(lines.len());
        match rng.below(7) {
            0 => {
                lines.remove(at);
            }
            1 => lines.insert(at, lines[at].clone()),
            2 => {
                if let Some((key, _)) = lines[at].split_once(" = ") {
                    lines[at] = format!("{key} = {}", rng.pick(VALUES));
                }
            }
            3 => lines.insert(at, format!("{} = {}", rng.pick(KEYS), rng.pick(VALUES))),
            4 => lines.insert(at, format!("[{}]", rng.pick(KEYS))),
            5 => {
                let mut b = lines[at].clone().into_bytes();
                if !b.is_empty() {
                    let i = rng.below(b.len());
                    b[i] ^= 1 << rng.below(8);
                }
                lines[at] = String::from_utf8_lossy(&b).into_owned();
            }
            _ => {
                let other = rng.below(lines.len());
                lines.swap(at, other);
            }
        }
        if lines.is_empty() {
            break;
        }
    }
    lines.join("\n")
}

fn env(rng: &mut Rng) -> Vec<(String, String)> {
    let names = [
        "RADIXD_METRICS__BIND",
        "RADIXD_JAVA__STOP_GRACE_SECONDS",
        "RADIXD_NODE_TYPE",
        "RADIXD_NOPE",
        "RADIXD_JAVA",
        "RADIXD_JAVA__DIST_DIR__X",
        "RADIXD_",
        "RADIXD___",
        "OTHER",
    ];
    (0..rng.below(3))
        .map(|_| (rng.pick(&names).to_owned(), rng.pick(VALUES).to_owned()))
        .collect()
}

fn same(a: &Result<Checked, ConfigError>, b: &Result<Checked, ConfigError>) -> bool {
    format!("{a:?}") == format!("{b:?}")
}

#[test]
fn mutated_files_and_overrides_never_panic_and_errors_point_inside_the_file() {
    let mut rng = Rng(0xc0f1_9000_0000_0001);
    let mut accepted = 0;
    for _ in 0..cases() {
        let text = mutate(&mut rng);
        let vars = env(&mut rng);
        let env: Vec<(&str, &str)> = vars.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let first = check(&text, env.clone());
        assert!(
            same(&first, &check(&text, env.clone())),
            "not deterministic: {text}"
        );
        accepted += usize::from(first.is_ok());
        if let Err(ConfigError::Syntax { line, column }) = first {
            let lines = text.lines().count().max(1);
            assert!(
                line >= 1 && line <= lines + 1,
                "line {line} of {lines}: {text}"
            );
            assert!(column >= 1, "{text}");
        }
    }
    // Both sides are reached: some files pass, most do not.
    assert!(accepted > cases() / 100 && accepted < cases(), "{accepted}");
}

#[test]
fn an_accepted_edit_always_leaves_a_file_that_checks() {
    let mut rng = Rng(0xc0f1_9000_0000_0002);
    let mut edited_ok = 0;
    for _ in 0..cases() / 2 {
        let text = if rng.below(2) == 0 {
            FULL.to_owned()
        } else {
            mutate(&mut rng)
        };
        let key = rng.pick(KEYS);
        let raw = rng.pick(VALUES).trim_matches('"');
        let vars = env(&mut rng);
        let env: Vec<(&str, &str)> = vars.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        if let Ok(edited) = set_key(&text, key, raw, &env) {
            edited_ok += 1;
            let again = check(&edited.text, env.clone());
            assert!(
                again.is_ok(),
                "{key} = {raw} gave a file that fails: {again:?}\n{}",
                edited.text
            );
        }
    }
    assert!(edited_ok > cases() / 200, "{edited_ok}");
}
