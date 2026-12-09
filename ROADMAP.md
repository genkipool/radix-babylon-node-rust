# Roadmap / Hoja de ruta

*English first; Spanish below. / Primero en inglés; en español más abajo.*

Status as of 2026-12-09. Legend: ✅ done · 🔄 in progress · ⏳ not started.

## Phases

The work has two blocks. **Block A** removes the need for the Radix Gateway: `radixd` runs the
official Java node as a child process and adds the indexer, a Gateway-compatible API, history
export and peer-to-peer access. **Block B** then replaces the Java node, piece by piece, with Rust
inside the same binary, without changing the CLI, the configuration or the operator's data. Both
downloads (Java-backed and pure Rust) will stay available side by side.

Every phase closes only when the full QA (`scripts/qa/all.sh`) is green and an independent review
scores every dimension at 9/10 or more.

### Block A: no Gateway

| Phase | What it delivers | Status |
|---|---|---|
| F0 | Baseline measurements of real nodes, recordings of Gateway answers, project scaffolding | ✅ |
| F1 | `radixd` as a single binary that installs, configures and supervises a lighter Java node, with memory under control | ✅ code and review passed; 🔄 7-day endurance runs |
| F2 | Ingestion and indexes: read and verify the ledger stream, derive balances, vaults and NFTs, seed the indexes from a node's state | 🔄 |
| F3 | Gateway-compatible API (existing apps work by changing only the URL), transaction submission, public mode | 🔄 |
| F4 | Export of the ledger history to Parquet with indexes, automatic upload (archive.org, Hugging Face, S3) and an API over it | ⏳ |
| F5 | iroh: access without certificates or open ports, P2P distribution of history segments, own relays | ⏳ |
| F6 | Clients (wallets, connector, dApp toolkit) that no longer need a central URL | ⏳ |
| F7 | Native reads in the node, optional indexer, retirement of the Gateway | ⏳ |

### Block B: the node in Rust

| Phase | What it delivers | Status |
|---|---|---|
| F8 | Sans-IO test base, recording and shadow comparison against the Java node | ⏳ |
| F9 | Network-free pieces in Rust (vertex store, safety rules, mempool relay, configuration) called from Java | ⏳ |
| F10 | Ledger sync in Rust | ⏳ |
| F11 | P2P network in Rust, byte-for-byte compatible with Java nodes | ⏳ |
| F12 | Consensus in Rust: shadow mode first, then following mainnet, then voting | ⏳ |
| F13 | No JVM in the Rust variant; full node within a 4 GB memory budget | ⏳ |
| F14 | iroh/QUIC transport between Rust nodes (added; TCP always stays) | ⏳ |

## Done so far

### F0
- Seven-day measurement campaign of a mainnet full node and a Stokenet validator (memory, CPU,
  disk I/O, API load) with the harness in `bench/`.
- Recordings of real Gateway answers for every route the clients use, kept outside this repository
  and used as the conformance suite.

### F1 (this branch, `main`)
- Single `radixd` binary: `init`, `run`, `config`, `systemd`, `import`, `key info`, `doctor`,
  `status`, `node`, `storage`, `api`, `update`, `ledger snapshot` (see `radixd help`).
- Supervision of the Java node: start, health checks, clean stop, restart, update with automatic
  roll-back, snapshots with manifests.
- Hardened systemd unit (`systemd-analyze security`: 1.6 OK); `RemoveIPC` only for a user of the
  node's own.
- Memory: lighter Java profile measured on a mainnet full node copy at ~2.6–2.9 GiB against
  9.5 GiB with the stock 16 GB heap; `radixd` itself ~12 MiB.
- Admin socket and metrics bounded against slow or abusive clients.
- Spanish and English messages.
- QA: formatting, clippy, tests, coverage, mutation testing, leak checks, supply chain, secrets,
  personal data and memory budget gates.

Still open in F1: the 7-day endurance runs with an 8 GB and a 4.5 GB memory limit, and a 24 h
memory sample with swap.

### F2 and F3 (development branch, not yet published)
- Ledger stream reader with verification of hashes and signatures; fees, tips, fungible and
  non-fungible balances identical to the node's, from genesis.
- Index store, indexer and sync pipeline; seeding the indexes from a node's state (a mainnet seed
  takes about 1.5 h and under 2 GiB of memory).
- Gateway-compatible routes, identical to the Gateway on the recorded answers; live, the only
  differences left come from receipts the node has already pruned:
  `status/*`, `state/entity/page/{fungibles,fungible-vaults,non-fungibles,non-fungible-vaults,non-fungible-vault/ids}`,
  `state/non-fungible/{ids,data,location}`, `state/key-value-store/{keys,data}`,
  `transaction/construction`, and reads at past ledger versions.

---

# Hoja de ruta (español)

Estado a 2026-12-09. Leyenda: ✅ hecho · 🔄 en curso · ⏳ sin empezar.

## Fases

El trabajo tiene dos bloques. El **Bloque A** quita la necesidad del Gateway de Radix: `radixd`
ejecuta el nodo Java oficial como proceso hijo y añade el indexador, una API compatible con la del
Gateway, la exportación del historial y el acceso P2P. El **Bloque B** sustituye después el nodo
Java, pieza a pieza, por Rust dentro del mismo binario, sin cambiar la CLI, la configuración ni los
datos del operador. Las dos descargas (con Java y 100 % Rust) seguirán disponibles.

Una fase solo se cierra con la QA completa (`scripts/qa/all.sh`) en verde y una revisión
independiente que ponga 9/10 o más en todas las dimensiones.

### Bloque A: sin Gateway

| Fase | Qué entrega | Estado |
|---|---|---|
| F0 | Mediciones de partida de nodos reales, grabaciones de respuestas del Gateway, andamiaje | ✅ |
| F1 | `radixd` como binario único que instala, configura y supervisa un nodo Java más ligero, con la memoria controlada | ✅ código y revisión aprobados; 🔄 pruebas de resistencia de 7 días |
| F2 | Ingesta e índices: leer y verificar el *stream* del ledger, derivar saldos, vaults y NFT, sembrar los índices desde el estado de un nodo | 🔄 |
| F3 | API compatible con el Gateway (las apps funcionan cambiando solo la URL), envío de transacciones, modo público | 🔄 |
| F4 | Exportación del historial a Parquet con índices, subida automática (archive.org, Hugging Face, S3) y una API sobre ella | ⏳ |
| F5 | iroh: acceso sin certificados ni puertos abiertos, distribución P2P de segmentos del historial, relés propios | ⏳ |
| F6 | Clientes (wallets, conector, dApp toolkit) que ya no necesitan una URL central | ⏳ |
| F7 | Lecturas nativas en el nodo, indexador opcional y retirada del Gateway | ⏳ |

### Bloque B: el nodo en Rust

| Fase | Qué entrega | Estado |
|---|---|---|
| F8 | Base de pruebas sans-IO, grabación y comparación en sombra con el nodo Java | ⏳ |
| F9 | Piezas sin red en Rust (vertex store, safety rules, retransmisión de la mempool, configuración) llamadas desde Java | ⏳ |
| F10 | Sincronización del ledger en Rust | ⏳ |
| F11 | Red P2P en Rust, compatible byte a byte con los nodos Java | ⏳ |
| F12 | Consenso en Rust: primero en sombra, después siguiendo mainnet, después votando | ⏳ |
| F13 | Sin JVM en la variante Rust; nodo completo dentro de 4 GB de memoria | ⏳ |
| F14 | Transporte iroh/QUIC entre nodos Rust (añadido; el TCP se mantiene siempre) | ⏳ |

## Lo que ya está hecho

### F0
- Campaña de medición de 7 días de un nodo completo de mainnet y un validador de Stokenet
  (memoria, CPU, E/S de disco, carga de la API) con el arnés de `bench/`.
- Grabaciones de respuestas reales del Gateway para cada ruta que usan los clientes; se guardan
  fuera de este repositorio y sirven de suite de conformidad.

### F1 (esta rama, `main`)
- Binario único `radixd`: `init`, `run`, `config`, `systemd`, `import`, `key info`, `doctor`,
  `status`, `node`, `storage`, `api`, `update`, `ledger snapshot` (ver `radixd help`).
- Supervisión del nodo Java: arranque, comprobaciones de salud, parada limpia, reinicio,
  actualización con vuelta atrás automática y snapshots con manifiesto.
- Unidad systemd endurecida (`systemd-analyze security`: 1,6 OK); `RemoveIPC` solo con un usuario
  propio del nodo.
- Memoria: perfil Java más ligero medido en una copia de un nodo completo de mainnet, en
  ~2,6–2,9 GiB frente a 9,5 GiB con el montón de serie de 16 GB; `radixd` en sí, ~12 MiB.
- Socket de administración y métricas acotados frente a clientes lentos o abusivos.
- Mensajes en español e inglés.
- QA: formato, clippy, pruebas, cobertura, mutantes, fugas, cadena de suministro, secretos, datos
  personales y presupuesto de memoria.

Pendiente de F1: las pruebas de resistencia de 7 días con límites de 8 GB y 4,5 GB, y un muestreo
de memoria de 24 h contando el swap.

### F2 y F3 (rama de desarrollo, aún sin publicar)
- Lector del *stream* del ledger con verificación de hashes y firmas; comisiones, propinas y saldos
  fungibles y no fungibles idénticos a los del nodo desde la génesis.
- Almacén de índices, indexador y *pipeline* de sincronización; siembra de los índices desde el
  estado de un nodo (en mainnet tarda ~1,5 h y usa menos de 2 GiB de memoria).
- Rutas compatibles con el Gateway, idénticas a él en las respuestas grabadas; en vivo, las únicas
  diferencias que quedan vienen de recibos que el nodo ya ha podado: `status/*`,
  `state/entity/page/{fungibles,fungible-vaults,non-fungibles,non-fungible-vaults,non-fungible-vault/ids}`,
  `state/non-fungible/{ids,data,location}`, `state/key-value-store/{keys,data}`,
  `transaction/construction` y lecturas en versiones anteriores del ledger.
