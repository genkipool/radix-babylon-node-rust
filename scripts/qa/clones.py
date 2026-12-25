#!/usr/bin/env python3
"""Copied code across the workspace, whichever phase wrote each copy.

Rust is cut into tokens with identifiers and literals normalized, so a copy with renamed
variables is still found; runs of one short shape (enum-to-text tables, field lists) are not
logic and are skipped. Each group has its own minimum length: production code (`src`) 100
tokens, tests and labs (`examples/`, `benches/`) 120.

  clones.py              the gate: a pair of files sharing code that is not in
                         scripts/qa/clone-baseline.txt (or more pairs than it allows) fails
  clones.py --list [G]   every clone region of group G (src, tests, labs), longest first
  clones.py --self-test  the detector finds a renamed copy and skips a table
"""
import hashlib, os, re, sys

KEYWORDS = set("""as async await break const continue crate dyn else enum extern false fn for if impl in
let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use
where while Some None Ok Err Option Result Vec String Box""".split())
TOKEN = re.compile(r"""
  (?P<ws>\s+) | (?P<lc>//[^\n]*) | (?P<bc>/\*.*?\*/) |
  (?P<raw>r\#*"(?:.|\n)*?"\#*) | (?P<str>b?"(?:\\.|[^"\\])*") | (?P<chr>b?'(?:\\.|[^'\\])'(?!\w)) |
  (?P<life>'[A-Za-z_]\w*) | (?P<num>\d[\w.]*) | (?P<id>[A-Za-z_]\w*) | (?P<p>::|->|=>|[^\s\w])
""", re.S | re.X)

def tokens(text):
    out, line = [], 1
    for m in TOKEN.finditer(text):
        kind, s = m.lastgroup, m.group()
        if kind in ("ws", "lc", "bc"):
            pass
        elif kind in ("str", "raw", "chr"):
            out.append(("S", line))
        elif kind == "num":
            out.append(("N", line))
        elif kind == "id":
            out.append((s if s in KEYWORDS else "I", line))
        elif kind != "life":
            out.append((s, line))
        line += s.count("\n")
    return out

def group(path):
    if path.endswith("_tests.rs") or "/tests/" in path or path.endswith("/tests.rs"):
        return "tests"
    if "/examples/" in path or "/benches/" in path:
        return "labs"
    return "src"

def varied(kinds):
    """A run of one short shape (`Self::A => "a",` rows, field lists) is a table, not logic."""
    grams = {tuple(kinds[i:i + 6]) for i in range(len(kinds) - 5)}
    return len(grams) >= 0.5 * len(kinds)

MIN_TOKENS = {"src": 100, "tests": 120, "labs": 120}


def clones(root, want):
    n = MIN_TOKENS[want]
    files = {}
    for d, _, names in os.walk(os.path.join(root, "crates")):
        if "/target" in d:
            continue
        for name in names:
            if name.endswith(".rs"):
                p = os.path.relpath(os.path.join(d, name), root)
                if group(p) == want:
                    files[p] = tokens(open(os.path.join(root, p), encoding="utf-8").read())
    seen = {}
    for p, t in files.items():
        kinds = [k for k, _ in t]
        for i in range(len(t) - n + 1):
            h = hashlib.blake2b("\x00".join(kinds[i:i + n]).encode(), digest_size=12).digest()
            seen.setdefault(h, []).append((p, i))
    # Pair windows, then grow each pair into a maximal region.
    pairs = {}
    for locs in seen.values():
        if len(locs) < 2 or len(locs) > 20:
            continue
        a = locs[0]
        for b in locs[1:]:
            if a[0] == b[0] and abs(a[1] - b[1]) < n:
                continue
            pairs.setdefault((a[0], b[0]), []).append((a[1], b[1]))
    regions = []
    for (fa, fb), starts in pairs.items():
        starts.sort()
        cur = None
        for ia, ib in starts:
            if cur and ia <= cur[1] + 1 and ib - ia == cur[2]:
                cur[1] = ia
            else:
                if cur:
                    regions.append((fa, fb, cur))
                cur = [ia, ia, ib - ia]
        if cur:
            regions.append((fa, fb, cur))
    out = []
    for fa, fb, (s, e, off) in regions:
        ta, tb = files[fa], files[fb]
        length = e - s + n
        la = (ta[s][1], ta[e + n - 1][1])
        lb = (tb[s + off][1], tb[e + off + n - 1][1])
        if not varied([k for k, _ in ta[s:e + n]]):
            continue
        out.append((length, f"{fa}:{la[0]}-{la[1]}", f"{fb}:{lb[0]}-{lb[1]}"))
    return sorted(out, reverse=True)


def file_pairs(found):
    counts = {}
    for _, a, b in found:
        key = tuple(sorted((a.split(":")[0], b.split(":")[0])))
        counts[key] = counts.get(key, 0) + 1
    return counts


def baseline(path):
    """group<TAB>fileA<TAB>fileB<TAB>clones allowed<TAB>reason; lines starting with # skipped."""
    allowed = {}
    for line in open(path, encoding="utf-8"):
        if line.startswith("#") or not line.strip():
            continue
        g, a, b, count, reason = line.rstrip("\n").split("\t")
        if not reason.strip():
            sys.exit(f"clone-baseline.txt: {a} {b} has no reason")
        allowed[(g,) + tuple(sorted((a, b)))] = int(count)
    return allowed


def gate(root):
    allowed = baseline(os.path.join(root, "scripts/qa/clone-baseline.txt"))
    fail, used = False, set()
    for g in MIN_TOKENS:
        found = clones(root, g)
        for (a, b), count in sorted(file_pairs(found).items()):
            key = (g, a, b)
            used.add(key)
            if count > allowed.get(key, 0):
                fail = True
                print(f"  copied code ({g}): {a} and {b}: {count} clone(s), {allowed.get(key, 0)} allowed")
                for length, x, y in found:
                    if {x.split(":")[0], y.split(":")[0]} == {a, b}:
                        print(f"      {length} tokens: {x}  {y}")
            elif count < allowed[key]:
                fail = True
                print(f"  lower the baseline ({g}): {a} and {b} now {count} (allowed {allowed[key]})")
    for key in sorted(set(allowed) - used):
        fail = True
        print(f"  remove from clone-baseline.txt ({key[0]}): {key[1]} and {key[2]} share no code now")
    if not fail:
        print("  no copied code beyond the baseline")
    return 1 if fail else 0


def self_test():
    import tempfile
    body = """
pub fn total(rows: &[(u64, i64)], at: u64) -> Result<i64, Error> {
    let mut sum = 0i64;
    for (version, delta) in rows {
        if *version > at { continue; }
        match sum.checked_add(*delta) {
            Some(next) => sum = next,
            None => return Err(Error::Overflow { at, version: *version }),
        }
    }
    if sum < 0 { return Err(Error::Negative(sum)); }
    Ok(sum)
}
"""
    renamed = body.replace("total", "count").replace("rows", "items").replace("sum", "acc")
    table = "impl T { pub const fn name(self) -> &'static str { match self {\n" + "".join(
        f'        Self::K{i} => "k{i}",\n' for i in range(40)) + "    } } }\n"
    sources = {"a": body, "b": renamed, "c": table, "d": table.replace("T", "U")}
    with tempfile.TemporaryDirectory() as root:
        for name, text in sources.items():
            os.makedirs(os.path.join(root, f"crates/{name}/src"))
            open(os.path.join(root, f"crates/{name}/src/lib.rs"), "w").write(text)
        pairs = file_pairs(clones(root, "src"))
        lib = "crates/{}/src/lib.rs".format
        if (lib("a"), lib("b")) not in pairs or (lib("c"), lib("d")) in pairs or len(pairs) != 1:
            print(f"  self-test FAILED: {pairs}")
            return 1
    print("  self-test: a renamed copy is found, a table is not")
    return 0


def main():
    root = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "../.."))
    if "--self-test" in sys.argv:
        return self_test()
    if "--list" in sys.argv:
        i = sys.argv.index("--list")
        g = sys.argv[i + 1] if len(sys.argv) > i + 1 else "src"
        for length, a, b in clones(root, g):
            print(f"{length}\t{a}\t{b}")
        return 0
    return self_test() or gate(root)


sys.exit(main())
