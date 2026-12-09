# CI minutes budget

[Español](CI-BUDGET.es.md) · [README](../README.md)

This repository runs on standard GitHub-hosted Linux runners (`ubuntu-24.04`) with all actions
pinned by full commit SHA, minimal `permissions`, and no production secrets.

## Active workflows (Phase F1)

| Workflow | Trigger | Estimated duration (cached) | Monthly budget |
|---|---|---|---|
| `hygiene.yml` (`zizmor`, secrets, personal data, tracked files) | every push and PR (including docs-only) | < 1 min | ~15–30 min |
| `qa.yml` (`scripts/qa/all.sh`) | push/PR (excluding `**.md`), daily (`05:17 UTC`) | ~6–10 min | ~250–450 min |
| `release-build.yml` (`x86_64`, `aarch64`) | push to `main` (Rust/build paths), weekly (Sun `04:23 UTC`) | ~15–25 min total (2 jobs) | ~120–250 min |
| `monthly-heavy.yml` (`mutants`) | monthly (1st, `03:11 UTC`), manual | ~30–60 min | ~60 min |
| `upstream-watch.yml` | daily (`06:15 UTC`), manual | < 1 min | ~15 min |

Total steady-state budget: **~500–850 runner minutes/month** (well within free limits for public
repositories and low enough to stay fast for contributors).

## Planned additions by phase

- **Phase F2:** add scheduled `cargo-fuzz` (libFuzzer) for binary decoders (`ingest` SBOR stream)
  and Kani/Miri checks for pure crates.
- **Phase F3:** add the reproducible **GitHub Releases** workflow (`SHA256SUMS`, manifests,
  maintainer signatures) starting with the Java-backed no-Gateway variant.
- **Block B (Phases F8–F13):** add Miri, ASan/LSan sanitizers (FFI/JNI), long fuzzing
  (P2P/DSON/consensus), Kani and Quint to `monthly-heavy.yml`, and add the pure Rust no-Gateway
  variant to the **GitHub Releases** workflow so both downloads remain published side by side.
