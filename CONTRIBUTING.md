# Contributing

[Español](CONTRIBUTING.es.md) · [README](README.md) · [Architecture](docs/ARCHITECTURE.md)

For whoever wants to change the code or the pages. A vulnerability is not reported here:
[security policy](SECURITY.md).

[Build it](README.md#build-and-check) first, then turn on the checks made at each commit (they need
`gitleaks`):

```sh
git config core.hooksPath .githooks
```

Before a pull request, run what CI will run. The tools it needs are installed in
[`qa.yml`](.github/workflows/qa.yml), except `jq` and Python 3, which GitHub's machines already have:

```sh
for part in lint tests coverage; do QA_GROUP=$part scripts/qa/all.sh || break; done
```

The fourth part, `local`, compares with ledger data that is not in the repository: you do not need it.

What the checks refuse, among other things:

- a new line of code that no test runs;
- a page whose other language lacks a section, a table row or a code block. A sentence changed in one
  language only is not noticed: change `X.md` and `X.es.md` together;
- a sentence for the operator written in the code: they live in `crates/i18n/locales`, in both languages;
- a key of `radixd.toml` missing from the [configuration reference](docs/guides/configuration.md);
- a file of code over 400 lines.
