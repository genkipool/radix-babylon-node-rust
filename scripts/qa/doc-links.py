#!/usr/bin/env python3
"""The repository's Markdown pages: links that resolve and English/Spanish twins in step.

  doc-links.py              the gate: every relative link and #anchor resolves; a page links
                            to pages of its own language (its twin excepted); every X.md has
                            an X.es.md (and back) with the same headings levels, tables rows
                            and code blocks; a figure with a unit (MiB, GB, min, s, ms, %, years…)
                            is written on one English page only, save those in SAME_FIGURE
  doc-links.py --self-test  each kind of breach is caught on a few made-up pages

Pages without a twin by design are listed in NO_TWIN. Links inside code are not links.
"""
import os, re, subprocess, sys

NO_TWIN = {"NOTES.md"}
LINK = re.compile(r"""(?:\]\(|\bhref=")([^)\s"]+)[)"]""")
FENCE = re.compile(r"^\s*(```|~~~)")
# A measured figure is written once, where it was measured; other pages link to it. A figure
# with a unit on two English pages is a copy, unless it is listed here, with why. An entry
# that no longer repeats fails, so the list only shrinks.
FIGURE = re.compile(r"(?<![\w.,])(\d[\d,.]*)\s?(MiB|GiB|KiB|GB|min|minutes|years|hours|h|ms|s|%)(?![\w])")
SAME_FIGURE = {
    "102min": "the seeding time of F2, which F3 compares its own with, linked there",
    "30s": "unrelated: a timeout of radixd (threat model) and one of the official Gateway (OFFICIAL-ISSUES)",
    "200ms": "unrelated: the tip poll interval and the admin socket's line timer (both constants)",
    "2GiB": "unrelated: the Java heap (F1) and the export page body cap (threat model), both constants",
    "31GiB": "the test machine's RAM, described on each page that measured on it",
    "8GB": "unrelated: the memory limit the project sets itself (ROADMAP) and the machine to buy (requirements)",
    "60s": "java.stop_grace_seconds, a default quoted where it matters",
    "67%": "unrelated: base64 against hex page size, and an API memory drop",
}

def slug(heading):
    """GitHub's anchor for a heading: lower case, punctuation dropped, spaces to hyphens."""
    text = re.sub(r"`|\*|_(?=\W)|(?<=\W)_", "", heading.strip().lower())
    return re.sub(r"[^\w\- ]", "", text).replace(" ", "-")

def prose(text, keep_code=False):
    """The lines outside fenced code as (number, line), inline code blanked unless kept."""
    inside = False
    for n, line in enumerate(text.splitlines(), 1):
        if FENCE.match(line):
            inside = not inside
            continue
        if not inside:
            yield n, line if keep_code else re.sub(r"`[^`]*`", "``", line)

def shape(text):
    """What two twins must share: heading levels in order, table rows, code blocks."""
    levels, rows = [], 0
    for _, line in prose(text):
        m = re.match(r"(#+)\s", line)
        if m:
            levels.append(len(m.group(1)))
        elif line.lstrip().startswith(("|", "<tr>")):
            rows += 1
    fences = sum(1 for line in text.splitlines() if FENCE.match(line)) // 2
    return levels, rows, fences

def anchors(text):
    return {slug(line.lstrip("#")) for _, line in prose(text, keep_code=True)
            if re.match(r"#+\s", line)}

def twin(path):
    return path[:-6] + ".md" if path.endswith(".es.md") else path[:-3] + ".es.md"

def breaches(pages):
    """pages: {path: text} of every Markdown page; other paths that exist go in with None."""
    found = []
    docs = {p: t for p, t in pages.items() if t is not None}
    for page, text in sorted(docs.items()):
        if page not in NO_TWIN and twin(page) not in docs:
            found.append(f"{page}: no twin {twin(page)}")
        for n, line in prose(text):
            for target in LINK.findall(line):
                if re.match(r"[a-z]+:", target):
                    continue
                path, _, anchor = target.partition("#")
                full = os.path.normpath(os.path.join(os.path.dirname(page), path)) if path else page
                if full not in pages:
                    found.append(f"{page}:{n}: broken link {target}")
                    continue
                if anchor and full in docs and anchor not in anchors(docs[full]):
                    found.append(f"{page}:{n}: no heading #{anchor} in {full}")
                own_language = full.endswith(".es.md") == page.endswith(".es.md")
                if full.endswith(".md") and not own_language and full != twin(page) and twin(full) in docs:
                    found.append(f"{page}:{n}: links {full}, not its twin in this page's language")
    found += repeated_figures(docs)
    for page in sorted(p for p in docs if p.endswith(".es.md") and twin(p) in docs):
        en, es = shape(docs[twin(page)]), shape(docs[page])
        for name, a, b in zip(("heading levels", "table rows", "code blocks"), en, es):
            if a != b:
                found.append(f"{page}: {name} differ from {twin(page)}: {a} against {b}")
    return found

def repeated_figures(docs):
    where = {}
    for page, text in docs.items():
        if page.endswith(".es.md"):
            continue
        for n, line in prose(text):
            for number, unit in FIGURE.findall(line):
                where.setdefault(number + unit.replace("minutes", "min"), {}).setdefault(page, n)
    found = [f"{p}:{n}: {fig} is also on {', '.join(sorted(set(pages) - {p}))}: link to one page"
             for fig, pages in sorted(where.items()) if len(pages) > 1 and fig not in SAME_FIGURE
             for p, n in sorted(pages.items())[1:]]
    found += [f"SAME_FIGURE lists {fig}, no longer on two pages: drop it"
              for fig in SAME_FIGURE if len(where.get(fig, {})) < 2]
    return found

def self_test():
    good = {
        "README.md": "# A\n\nSeeded in 102 min.\n\n[Es](README.es.md) · [Docs](docs/B.md#two-words)\n\n| a |\n|---|\n\n<tr><td><a href=\"docs/B.md\">b</a></td></tr>\n\n```sh\n[x](nowhere.md)\n```\n",
        "README.es.md": "# A\n\n[En](README.md) · [Docs](docs/B.es.md#dos-palabras)\n\n| a |\n|---|\n\n<tr><td><a href=\"docs/B.es.md\">b</a></td></tr>\n\n```sh\n[x](nowhere.md)\n```\n",
        "docs/B.md": "# B\n\n## Two `words`\n\n[up](../README.md) [lic](../LICENSE)\n",
        "docs/B.es.md": "# B\n\n## Dos `palabras`\n\n[arriba](../README.es.md) [lic](../LICENSE)\n",
        "LICENSE": None,
        "NOTES.md": "[notes](README.md)\n",
    }
    saved = dict(SAME_FIGURE)
    SAME_FIGURE.clear()
    try:
        return check_mutants(good)
    finally:
        SAME_FIGURE.update(saved)

def check_mutants(good):
    if breaches(good):
        print(f"  self-test FAILED: sound pages are refused: {breaches(good)}")
        return 1
    def change(path, old, new):
        assert old in good[path], (path, old)
        return {**good, path: good[path].replace(old, new, 1)}
    mutants = {
        "broken link": change("docs/B.md", "../LICENSE", "../LICENCE"),
        "missing anchor": change("README.md", "#two-words", "#three-words"),
        "other language": change("README.es.md", "docs/B.es.md", "docs/B.md"),
        "no twin": {k: v for k, v in good.items() if k != "docs/B.es.md"},
        "heading level": change("docs/B.es.md", "## Dos", "### Dos"),
        "table row": change("README.es.md", "|---|\n", "|---|\n| b |\n"),
        "broken HTML link": change("README.md", 'href="docs/B.md"', 'href="docs/C.md"'),
        "HTML table row": change("README.es.md", "</td></tr>\n", "</td></tr>\n<tr><td></td></tr>\n"),
        "code block": change("README.es.md", "```sh\n[x](nowhere.md)\n```\n", ""),
        "repeated figure": change("docs/B.md", "# B\n", "# B\n\nSeeded in 102 min.\n"),
    }
    survived = [name for name, pages in mutants.items() if not breaches(pages)]
    SAME_FIGURE["9GB"] = "an allowance for a figure no page repeats"
    if not breaches(good):
        survived.append("stale SAME_FIGURE entry")
    del SAME_FIGURE["9GB"]
    if survived:
        print(f"  self-test FAILED: not caught: {survived}")
        return 1
    print(f"  self-test: {len(mutants)} kinds of breach caught, sound pages pass")
    return 0

def main():
    if "--self-test" in sys.argv:
        return self_test()
    if self_test():
        return 1
    root = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    files = subprocess.run(["git", "ls-files", "-z"], cwd=root, capture_output=True,
                           text=True, check=True).stdout.split("\0")
    pages = {}
    for path in filter(None, files):
        if path.endswith(".md") and not path.startswith("testdata/"):
            with open(os.path.join(root, path), encoding="utf-8") as f:
                pages[path] = f.read()
        else:
            pages[path] = None
    for d in {os.path.dirname(p) for p in list(pages)}:
        while d and d not in pages:
            pages[d] = None
            d = os.path.dirname(d)
    found = breaches(pages)
    for line in found:
        print(f"  {line}")
    count = sum(1 for t in pages.values() if t is not None)
    if found:
        print(f"Doc links: {len(found)} problems in {count} pages")
        return 1
    print(f"Doc links: {count} pages, every link resolves, every twin in step")
    return 0

sys.exit(main())
