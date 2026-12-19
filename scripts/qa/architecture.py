#!/usr/bin/env python3
"""The workspace's crate graph against scripts/qa/architecture.txt.

  architecture.py              the gate: every crate is declared in one layer, depends only on
                               lower layers (its tests also on its own), test-only crates are
                               only dev-dependencies, pure crates use only the listed outside crates
  architecture.py --graph      the graph as cargo metadata gives it, one crate per line
  architecture.py --self-test  each kind of breach is caught on a small made-up graph
"""
import json, os, subprocess, sys

def read_rules(text):
    rules = {"layers": [], "layer_of": {}, "test_only": set(), "pure": set(), "pure_uses": set(), "errors": []}
    for n, line in enumerate(text.splitlines(), 1):
        words = line.split("#", 1)[0].split()
        if not words:
            continue
        key, rest = words[0], words[1:]
        if key == "layer" and len(rest) >= 2:
            rules["layers"].append(rest[0])
            for crate in rest[1:]:
                if crate in rules["layer_of"]:
                    rules["errors"].append(f"line {n}: {crate} is declared twice")
                rules["layer_of"][crate] = len(rules["layers"]) - 1
        elif key in ("test-only", "pure", "pure-uses") and rest:
            rules[key.replace("-", "_")].update(rest)
        else:
            rules["errors"].append(f"line {n}: not understood: {line.strip()}")
    for crate in sorted((rules["test_only"] | rules["pure"]) - set(rules["layer_of"])):
        rules["errors"].append(f"{crate} has a property but no layer")
    return rules

def graph(metadata):
    """{crate: [(dependency, kind)]} for the workspace members; kind is normal, build or dev."""
    members = set(metadata["workspace_members"])
    return {p["name"]: [(d["name"], d["kind"] or "normal") for d in p["dependencies"]]
            for p in metadata["packages"] if p["id"] in members}

def breaches(rules, crates):
    found = list(rules["errors"])
    layer_of, names = rules["layer_of"], rules["layers"]
    for crate in sorted(set(layer_of) - set(crates)):
        found.append(f"{crate} is declared but is not in the workspace")
    for crate, deps in sorted(crates.items()):
        if crate not in layer_of:
            found.append(f"{crate} is in no layer: add it to architecture.txt")
            continue
        mine = layer_of[crate]
        for dep, kind in deps:
            if dep not in crates:
                if crate in rules["pure"] and kind != "dev" and dep not in rules["pure_uses"]:
                    found.append(f"{crate} does no I/O but uses {dep}")
                continue
            if dep not in layer_of:
                continue  # reported once, as a crate in no layer
            if dep in rules["test_only"] and kind != "dev":
                found.append(f"{crate} ships {dep}, which is only for tests")
            theirs, limit = layer_of[dep], mine if kind == "dev" else mine - 1
            if theirs > limit and dep != crate:
                found.append(f"{crate} ({names[mine]}) has a {kind} dependency on {dep} ({names[theirs]})")
    return found

def self_test():
    rules = read_rules("""layer low a a2 t
layer mid b
layer top c
test-only t
pure b
pure-uses serde""")
    good = {"a": [("t", "dev")], "b": [("a", "normal"), ("serde", "normal"), ("tokio", "dev")],
            "c": [("b", "normal"), ("a", "build")], "a2": [("a", "dev")], "t": []}
    if breaches(rules, good):
        print(f"  self-test FAILED: a sound graph is refused: {breaches(rules, good)}")
        return 1
    mutants = {
        "upward dependency": {**good, "a": [("b", "normal")]},
        "same-layer normal dependency": {**good, "a2": [("a", "normal")]},
        "upward dev-dependency": {**good, "b": good["b"] + [("c", "dev")]},
        "test-only crate shipped": {**good, "c": [("t", "build")]},
        "pure crate does I/O": {**good, "b": good["b"] + [("tokio", "normal")]},
        "crate in no layer": {**good, "d": []},
        "declared crate gone": {k: v for k, v in good.items() if k != "c"},
    }
    survived = [name for name, crates in mutants.items() if not breaches(rules, crates)]
    twice = read_rules("layer x a\nlayer y a")["errors"]
    if survived or not twice:
        print(f"  self-test FAILED: not caught: {survived or ['crate declared twice']}")
        return 1
    print(f"  self-test: {len(mutants) + 1} kinds of breach caught, a sound graph passes")
    return 0

def main():
    if "--self-test" in sys.argv:
        return self_test()
    root = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    out = subprocess.run(["cargo", "metadata", "--format-version", "1", "--no-deps", "--offline"],
                         cwd=root, capture_output=True, text=True)
    if out.returncode:
        print(out.stderr)
        return 1
    crates = graph(json.loads(out.stdout))
    if "--graph" in sys.argv:
        for crate, deps in sorted(crates.items()):
            print(crate, "->", " ".join(sorted(f"{d}[{k}]" for d, k in deps if d in crates)))
        return 0
    if self_test():
        return 1
    with open(os.path.join(root, "scripts", "qa", "architecture.txt")) as f:
        found = breaches(read_rules(f.read()), crates)
    for line in found:
        print(f"  {line}")
    if found:
        print(f"Architecture: {len(found)} breaches of scripts/qa/architecture.txt")
        return 1
    print(f"Architecture: {len(crates)} crates, every dependency points down")
    return 0

sys.exit(main())
