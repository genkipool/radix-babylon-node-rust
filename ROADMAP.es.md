# Hoja de ruta

[English](ROADMAP.md) · [README](README.es.md)

Estado a 2026-12-18. Leyenda: ✅ hecho · 🔄 en curso · ⏳ sin empezar.

## Fases

El trabajo tiene dos bloques. El **Bloque A** quita la necesidad del Gateway de Radix: `radixd`
ejecuta el nodo Java oficial como proceso hijo y añade el indexador, una API compatible con la del
Gateway, la exportación del historial y el acceso P2P. El **Bloque B** sustituye después el nodo
Java, pieza a pieza, por Rust dentro del mismo binario, sin cambiar la CLI, la configuración ni los
datos del operador. Las dos descargas (con Java y 100 % Rust) seguirán disponibles.

Una fase solo se cierra con la QA completa (`scripts/qa/all.sh`) en verde .

### Bloque A: sin Gateway

| Fase | Qué entrega | Estado |
|---|---|---|
| F0 | Mediciones de partida de nodos reales, grabaciones de respuestas del Gateway, andamiaje | ✅ |
| F1 | `radixd` como binario único que instala, configura y supervisa un nodo Java más ligero, con la memoria controlada | ✅ código terminado; 🔄 pruebas de resistencia de 7 días |
| F2 | Ingesta e índices: leer y verificar el *stream* del ledger, derivar saldos, vaults y NFT, sembrar los índices desde el estado de un nodo | ✅ código terminado (rama `f2`); compilación del nodo en marcha en el nodo de producción de mainnet |
| F3 | API compatible con el Gateway (las apps funcionan cambiando solo la URL), envío de transacciones, modo público | 🔄 |
| F4 | Exportación del historial a Parquet con índices, subida automática al almacenamiento que elija cada operador y una API sobre ella | ⏳ |
| F5 | iroh: acceso sin certificados ni puertos abiertos, distribución P2P de segmentos del historial, relés propios | ⏳ |
| F6 | Clientes (wallets, conector, dApp toolkit, web `radix-community`) que ya no necesitan una URL central | ⏳ |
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

### F2 y el comienzo de F3 (rama `f2`, cerrada el 18-dic-2026 en la etiqueta `f2-closed`; F3 sigue en la rama `f3`)
- Lector del *stream* del ledger con verificación de hashes y firmas; comisiones, propinas y saldos
  fungibles y no fungibles idénticos a los del nodo desde la génesis.
- Almacén de índices, indexador y *pipeline* de sincronización; siembra de los índices desde el
  estado de un nodo (en mainnet tarda ~1,5 h y usa menos de 2,5 GiB de memoria).
- Rutas compatibles con el Gateway, idénticas a él en las respuestas grabadas; en vivo, las únicas
  diferencias que quedan vienen de recibos que el nodo ya ha podado: `status/*`,
  `state/entity/page/{fungibles,fungible-vaults,non-fungibles,non-fungible-vaults,non-fungible-vault/ids}`,
  `state/non-fungible/{ids,data,location}`, `state/key-value-store/{keys,data}`,
  `state/entity/page/metadata`, `state/account/page/{resource-preferences,authorized-depositors}`,
  `state/account-locker/page/vaults`, `state/account-lockers/touched-at`,
  `state/package/page/{blueprints,codes}`, `transaction/construction`
  y lecturas en versiones anteriores del ledger, elegidas por versión, fecha, época o época y ronda;
  una lectura de antes de que exista la entidad responde 404 «Entity not found», como el Gateway.
- `radixd run` abre el índice, sigue la punta del nodo (unos 0,1 s por detrás) y sirve la API
  desde el mismo proceso, por defecto solo en loopback.
- Un índice vacío se siembra desde la propia base de datos del nodo antes de seguir la punta
  (unas 1 h 41 min en mainnet en vez de unas 80 h desde el génesis por la Core API);
  `[index] start = "genesis"` conserva el camino lento, y `doctor` dice antes cuál se usará.
- Los validadores pueden compilar `radixd` sin el índice: 9,26 MB en vez de 20,76 MB, y unos
  6 MiB de memoria en reposo en vez de 14 MiB.
- Las peticiones se leen y se rechazan como lo hace el Gateway de mainnet (1.10.7), en un solo
  sitio: las mismas conversiones de tipos, rutas y textos de error, y cursores; las claves dadas
  como JSON programático (`key_json`) se leen y codifican como el Gateway y su toolkit.
- `state/entity/details` para cuentas, identidades, componentes, pools, validadores, account lockers
  y recursos, con el suministro total y las cantidades acuñadas y quemadas sacadas de los eventos de
  acuñación y quema desde el génesis; falta: código/blueprints/esquemas de paquetes, enlaces dApp de
  doble sentido y estado del access controller.
- Compilación F2 del nodo (rama `radixd-f2` del fork), en marcha en nuestro nodo completo de mainnet
  desde el 18-dic-2026 con el nombre `v1.4.0.0-radixd.0.2.0`: el stream del ledger se sirve en
  base64, así que una página reciente de 1000 transacciones ocupa 6,20 MB en vez de 9,23 MB en hex,
  y el indexador sigue al nodo directamente, a la par de su punta (0 versiones por detrás) y con unos 200 MiB de memoria.
- Las lecturas de la API usan un número acotado de hilos (`[index] api_read_threads`, por defecto
  la mitad de los núcleos), así que las peticiones pesadas ya no pueden quitarle todos los núcleos
  al nodo: con 4 hilos y carga pesada, 4,1 núcleos y 115 MiB en vez de 7,7 núcleos y 352 MiB, a
  cambio de un tercio de las peticiones por segundo de esa ruta.
- F3 (rama `f3`), primero las rutas pesadas: las búsquedas en el índice reutilizan un iterador por petición;
  `state/entity/details` con 20 direcciones atiende un 18 % más de peticiones por segundo (p99
  84 → 71 ms), una cuenta grande un 25 % más y `state/key-value-store/keys` un 55 % más.
