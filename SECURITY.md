# Security policy

[Español](SECURITY.es.md) · [README](README.md) · [Docs](docs/README.md)

For anyone who finds a vulnerability.

Report a vulnerability privately through GitHub's "Report a vulnerability" on this repository,
never in a public issue. Include the version (`radixd --version`), what an attacker sends, and what
happens. You will get an answer within 7 days.

## Scope

This software is experimental (phase F3, in development) and is not meant for validators. In
scope: the `radixd` binary, its admin socket, its MCP server, its Gateway-compatible API, its
metrics listener, the systemd units it writes and the release build scripts. Also in scope: the
fork's additions to the Java node (branches `radixd-f*` of genkipool/babylon-node, listed in
[The Java node fork](docs/ARCHITECTURE.md#the-java-node-fork)). Out of scope: the rest of the
official Radix Java node and its libraries.

The threat model is in [`docs/security/threat-model.md`](docs/security/threat-model.md).
