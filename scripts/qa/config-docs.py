#!/usr/bin/env python3
"""The configuration reference against the code: keys, defaults and the addresses the pages quote.

  config-docs.py              the gate: docs/guides/configuration.md and its Spanish twin have one row
                              per key of radixd.toml (read from the schema's structs), no row
                              that is not a key, and each constant of defaults.rs written in its
                              key's row; every 127.0.0.1 address and radixd path a page quotes
                              is one of those defaults or one of the Java node's own ports
  config-docs.py --self-test  each kind of drift is caught on a made-up schema and page

A new constant in defaults.rs must be added to KEY_OF, so it cannot go undocumented.
"""
import os, re, subprocess, sys

MODEL = "crates/config/src/model.rs"
DEFAULTS = "crates/config/src/model/defaults.rs"
PAGES = ("docs/guides/configuration.md", "docs/guides/configuration.es.md")
# Where the file itself lives, which a page may quote: no key of it, so not in KEY_OF. The second
# node of a machine has its own, named after its type: `config_path` beside it, `NodeType::name`.
CONFIG_FILE = ("crates/cli/src/install.rs", "DEFAULT_CONFIG")
# Constants that live elsewhere but are defaults a page may quote: (file, constant).
EXTRA_CONSTANTS = (("crates/cli/src/install.rs", "CLASS_DATA_ARCHIVE"),)
# The key whose row must show each constant's value.
KEY_OF = {
    "DEFAULT_METRICS_BIND": "metrics.bind",
    "DEFAULT_INDEX_DIR": "index.dir",
    "DEFAULT_INDEX_API_BIND": "index.api_bind",
    "MAX_INDEX_API_READ_THREADS": "index.api_read_threads",
    "DEFAULT_PUBLIC_BIND": "public.bind",
    "DEFAULT_ADMIN_SOCKET": "admin.socket",
    "DEFAULT_AUDIT_LOG": "admin.audit_log",
    "DEFAULT_HEALTH_URL": "java.health_url",
    "DEFAULT_STOP_GRACE_SECONDS": "java.stop_grace_seconds",
    "CLASS_DATA_ARCHIVE": "java.class_data_archive",
}
# The official node's own API ports (RadixNodeModule.java at v1.4.0.0): Core, System, Prometheus,
# Engine State. radixd reads them from the node's .config, not from defaults.rs.
JAVA_PORTS = {"3333", "3334", "3335", "3336"}
# The node's gossip listener, the one address meant for the network (same file, same tag).
JAVA_LISTENERS = {"0.0.0.0:30000"}
SECOND_FILE = re.compile(r'Self::Second\(\w+\) => format!\("(/etc/[^"{]*)\{\}([^"]*)"')
TYPE_NAME = re.compile(r'impl NodeType \{.*?fn name\(self\).*?match self \{(.*?)\}', re.S)
STRUCT = re.compile(r"pub struct (\w+) \{(.*?)\n\}", re.S)
FIELD = re.compile(r"^\s*pub (\w+): ([\w<>, ]+),", re.M)
CONST = re.compile(r"pub(?:\(crate\))? const (\w+): [\w&' ]+ = \"?([^\";]*)\"?;")
QUOTED = re.compile(r"(?:127\.0\.0\.1|localhost|0\.0\.0\.0):\d+|/(?:var/lib|run|etc)/radixd[^\s`)|<\"']*")

def keys(model):
    """Every key of the file, dotted, read from the structs reachable from `Config`."""
    structs = {name: FIELD.findall(body) for name, body in STRUCT.findall(model)}
    found = []
    def walk(name, prefix):
        for field, kind in structs[name]:
            inner = re.sub(r"^Option<(.*)>$", r"\1", kind)
            if inner in structs:
                walk(inner, f"{prefix}{field}.")
            else:
                found.append(prefix + field)
    walk("Config", "")
    return found

def rows(page):
    """{key: row text} for each table row whose first cell is one code span."""
    out = {}
    for line in page.splitlines():
        m = re.match(r"\|\s*`([\w.]+)`\s*\|", line)
        if m:
            out[m.group(1)] = line
    return out

def config_files(install, model):
    """radixd.toml and the second node's file of each type, as the program names them."""
    before, after = SECOND_FILE.search(install).groups()
    kinds = re.findall(r'"(\w+)"', TYPE_NAME.search(model).group(1))
    return [dict(CONST.findall(install))[CONFIG_FILE[1]]] + [before + k + after for k in kinds]

def drift(model, constants, pages, quoting, files=()):
    """model: model.rs text; constants: {name: value}; pages: {path: reference page};
    quoting: {path: any page} whose quoted addresses and paths are checked;
    files: where radixd.toml and the second node's file live, paths any page may quote."""
    found = []
    schema = keys(model)
    for name in constants:
        if name not in KEY_OF:
            found.append(f"{name}: a default with no key in KEY_OF")
        elif KEY_OF[name] not in schema:
            found.append(f"{name}: KEY_OF names {KEY_OF[name]}, not a key")
    for path, page in pages.items():
        table = rows(page)
        found += [f"{path}: no row for {k}" for k in schema if k not in table]
        found += [f"{path}: row {k} is not a key" for k in table if k not in schema]
        for name, value in constants.items():
            row = table.get(KEY_OF.get(name), "")
            if row and f"`{value}`" not in row:
                found.append(f"{path}: row {KEY_OF[name]} does not show {name} = `{value}`")
    known = {v for v in constants.values() if "/" in v or ":" in v}
    # The public port on loopback: the address a reverse proxy of the same machine is given.
    public = constants.get("DEFAULT_PUBLIC_BIND")
    known |= {"127.0.0.1:" + public.rpartition(":")[2]} if public else set()
    known |= set(files)
    known |= {f"127.0.0.1:{p}" for p in JAVA_PORTS} | JAVA_LISTENERS
    for path, page in sorted(quoting.items()):
        for n, line in enumerate(page.splitlines(), 1):
            for quoted in QUOTED.findall(line):
                # Equal to a default, or a folder of one: a mere substring would let
                # 127.0.0.1:52 or /var/lib/radixd/ind through.
                if quoted not in known and not any(k.startswith(quoted.rstrip("/") + "/") for k in known):
                    found.append(f"{path}:{n}: {quoted} is no default radixd or the node has")
    return found

def read_constants(root):
    with open(os.path.join(root, DEFAULTS), encoding="utf-8") as f:
        constants = dict(CONST.findall(f.read()))
    for path, name in EXTRA_CONSTANTS:
        with open(os.path.join(root, path), encoding="utf-8") as f:
            constants[name] = dict(CONST.findall(f.read()))[name]
    return constants

def self_test():
    model = ("pub struct Sub {\n    pub on: Option<bool>,\n}\n"
             "pub struct Section {\n    pub bind: Option<String>,\n    pub dir: Option<String>,\n    pub sub: Sub,\n}\n"
             "pub struct Config {\n    pub network: Network,\n    pub index: Section,\n}\n")
    constants = {"DEFAULT_INDEX_API_BIND": "127.0.0.1:5208", "DEFAULT_INDEX_DIR": "/var/lib/radixd/index"}
    page = ("| Key | Does | Default |\n|---|---|---|\n| `network` | x | required |\n"
            "| `index.bind` | x | `127.0.0.1:5208` |\n| `index.dir` | x | `/var/lib/radixd/index` |\n"
            "| `index.sub.on` | x | `false` |\nData under `/var/lib/radixd/`.\n"
            "Java's System API: `127.0.0.1:3334`.\n")
    saved = dict(KEY_OF)
    KEY_OF.clear()
    KEY_OF["DEFAULT_INDEX_API_BIND"] = "index.bind"
    KEY_OF["DEFAULT_INDEX_DIR"] = "index.dir"
    install = ('pub const DEFAULT_CONFIG: &str = "/etc/radixd/radixd.toml";\n'
               'Self::Second(t) => format!("/etc/radixd/{}.toml", t.name()),\n')
    names = 'impl NodeType {\n pub const fn name(self) -> &str {\n match self {\n Self::Full => "full",\n }'
    page += "Its files: `/etc/radixd/radixd.toml` and `/etc/radixd/full.toml`.\n"
    def run(m=model, c=constants, p=page):
        return drift(m, c, {"C.md": p}, {"C.md": p}, config_files(install, names))
    try:
        if run():
            print(f"  self-test FAILED: a sound page is refused: {run()}")
            return 1
        mutants = {
            "missing row": run(p=page.replace("| `index.sub.on` | x | `false` |\n", "")),
            "row not a key": run(p=page + "| `index.gone` | x | y |\n"),
            "new field": run(m=model.replace("pub on:", "pub off: Option<bool>,\n    pub on:")),
            "wrong default": run(p=page.replace("| `127.0.0.1:5208` |", "| `127.0.0.1:5209` |")),
            "constant without key": run(c={**constants, "DEFAULT_NEW": "1"}),
            "unknown port quoted": run(p=page.replace("3334", "3339")),
            "unknown path quoted": run(p=page + "Logs in `/var/lib/radixd/logs`.\n"),
            "part of a port quoted": run(p=page + "API on `127.0.0.1:52`.\n"),
            "localhost port quoted": run(p=page + "API on `localhost:5209`.\n"),
            "open port quoted": run(p=page + "Gossip on `0.0.0.0:30001`.\n"),
            "file of no node type quoted": run(p=page + "Its file is `/etc/radixd/archive.toml`.\n"),
            "part of a path quoted": run(p=page + "Index in `/var/lib/radixd/ind`.\n"),
        }
    finally:
        KEY_OF.clear()
        KEY_OF.update(saved)
    survived = [name for name, found in mutants.items() if not found]
    if survived:
        print(f"  self-test FAILED: not caught: {survived}")
        return 1
    print(f"  self-test: {len(mutants)} kinds of drift caught, a sound page passes")
    return 0

def main():
    if "--self-test" in sys.argv:
        return self_test()
    if self_test():
        return 1
    root = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    def text(path):
        with open(os.path.join(root, path), encoding="utf-8") as f:
            return f.read()
    files = subprocess.run(["git", "ls-files", "-z", "*.md"], cwd=root, capture_output=True,
                           text=True, check=True).stdout.split("\0")
    quoting = {p: text(p) for p in filter(None, files) if not p.startswith("testdata/")}
    own_files = config_files(text(CONFIG_FILE[0]), text(MODEL))
    for p in PAGES:
        quoting.setdefault(p, text(p))
    found = drift(text(MODEL), read_constants(root), {p: text(p) for p in PAGES}, quoting, own_files)
    for line in found:
        print(f"  {line}")
    if found:
        print(f"Config docs: {len(found)} problems")
        return 1
    print(f"Config docs: {len(keys(text(MODEL)))} keys, each with its row and default, "
          f"in {len(PAGES)} pages; quoted addresses and paths are defaults")
    return 0

sys.exit(main())
