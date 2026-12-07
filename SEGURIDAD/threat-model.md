# Threat model (kept per delivery; plan §4.6)

## F0 — surface today

| Input | Who controls it | Handling |
|---|---|---|
| `radixd.toml` | the operator (or whoever can write the config directory) | parsed by `toml`, unknown keys and values refused, schema version checked; nothing executed |
| `RADIXD_<SECTION>__<KEY>` environment | the operator, systemd, containers | only known keys accepted; errors name the variable, never its value |
| command line | the local user | fixed command set; unknown commands exit 2 |

No network listener, no file written, no secret read in F0.

## Rules that hold from now on

- Secrets never in `radixd.toml`, logs, metrics or `status` (plan §3.1).
- `unsafe` forbidden workspace-wide; any exception budgeted with a `SAFETY:` note.
- Every reader of attacker-controlled bytes gets a fuzz target before it ships (plan §4.3).
