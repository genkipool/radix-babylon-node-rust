# Security policy / Política de seguridad

Report a vulnerability privately through GitHub's "Report a vulnerability" on this repository,
never in a public issue. Include the version (`radixd --version`), what an attacker sends, and what
happens. You will get an answer within 7 days.

Informa de una vulnerabilidad en privado con "Report a vulnerability" de GitHub en este
repositorio, nunca en una issue pública. Incluye la versión, qué envía el atacante y qué ocurre.
Recibirás respuesta en 7 días.

## Scope / Alcance

This software is experimental (phase F1) and is not meant for validators. In scope: the `radixd`
binary, its admin socket, its MCP server, the systemd units it writes and the release build
scripts. Out of scope: the official Radix Java node and its libraries, which `radixd` runs as they
are published.

The threat model is in [`SEGURIDAD/threat-model.md`](SEGURIDAD/threat-model.md).
