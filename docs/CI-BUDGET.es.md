# Presupuesto de minutos de CI

[English](CI-BUDGET.md) · [README](../README.es.md)

Este repositorio se ejecuta en *runners* estándar de Linux de GitHub (`ubuntu-24.04`), con todas
las acciones fijadas por SHA completo de *commit*, `permissions` mínimos y sin secretos de
producción.

## Workflows activos (Fase F1)

| Workflow | Disparador | Duración estimada (con caché) | Presupuesto mensual |
|---|---|---|---|
| `hygiene.yml` (`zizmor`, secretos, datos personales, ficheros rastreados) | cada push y PR (incluidos cambios solo de `.md`) | < 1 min | ~15–30 min |
| `qa.yml` (`scripts/qa/all.sh`) | push/PR (excluyendo `**.md`), diario (`05:17 UTC`) | ~6–10 min | ~250–450 min |
| `release-build.yml` (`x86_64`, `aarch64`) | push a `main` (rutas Rust/build), semanal (dom `04:23 UTC`) | ~15–25 min en total (2 jobs) | ~120–250 min |
| `monthly-heavy.yml` (`mutants`) | mensual (día 1, `03:11 UTC`), manual | ~30–60 min | ~60 min |
| `upstream-watch.yml` | diario (`06:15 UTC`), manual | < 1 min | ~15 min |

Presupuesto total estimado en régimen: **~500–850 minutos de *runner*/mes** (holgado en
repositorios públicos y suficientemente rápido para colaboradores).

## Ampliaciones previstas por fase

- **Fase F2:** añadir `cargo-fuzz` (libFuzzer) programado sobre decodificadores binarios (*stream*
  SBOR en `ingest`) y comprobaciones Kani/Miri sobre *crates* puros.
- **Fase F3:** añadir el workflow reproducible de **GitHub Releases** (`SHA256SUMS`, manifiestos y
  firmas de mantenedores), empezando por la variante sin Gateway con Java.
- **Bloque B (Fases F8–F13):** añadir Miri, sanitizadores ASan/LSan (FFI/JNI), *fuzzing* largo
  (P2P/DSON/consenso), Kani y Quint a `monthly-heavy.yml`, e incorporar la variante sin Gateway
  100 % Rust al workflow de **GitHub Releases** para mantener siempre ambas descargas publicadas.
