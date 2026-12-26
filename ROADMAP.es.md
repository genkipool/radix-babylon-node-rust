# Hoja de ruta

[English](ROADMAP.md) · [README](README.es.md) · [Documentación](docs/README.es.md)

Para quien quiera saber qué está hecho y qué viene después.

Estado a 2026-12-25. Leyenda: ✅ hecho · 🔄 en curso · ⏳ sin empezar.

## Fases

El trabajo tiene dos bloques. El **Bloque A** quita la necesidad del Gateway de Radix: `radixd`
ejecuta el nodo Java de Babylon (el oficial o el pequeño fork de este proyecto) como proceso hijo y
añade el indexador, una API compatible con la del Gateway, la exportación del historial y el acceso
P2P. El **Bloque B** sustituye después el nodo Java, pieza a pieza, por Rust dentro del mismo
binario, sin cambiar la CLI, la configuración ni los datos del operador. Las dos descargas (con Java
y 100 % Rust) seguirán disponibles.

### Bloque A: sin Gateway

| Fase | Qué entrega | Estado |
|---|---|---|
| F0 | Mediciones de partida de nodos reales, grabaciones de respuestas del Gateway, andamiaje | ✅ |
| F1 | `radixd` como binario único que instala, configura y supervisa un nodo Java más ligero, con la memoria controlada | ✅ |
| F2 | Ingesta y el índice: leer y verificar el *stream* del ledger, derivar saldos, bóvedas y NFT, sembrar el índice desde el estado de un nodo | ✅ |
| F3 | API compatible con el Gateway (las apps funcionan cambiando solo la URL), envío de transacciones, modo público con límites por cliente | 🔄 |
| F4 | Exportación del historial a Parquet con índices, subida automática al almacenamiento que elija cada operador y una API sobre ella | ⏳ |
| F5 | iroh: acceso sin certificados ni puertos abiertos, distribución P2P de segmentos del historial, relés propios, aprobación de las acciones peligrosas del nodo en la Radix Wallet del operador | ⏳ |
| F6 | Clientes (billeteras, conector, dApp toolkit, web `radix-community`) que ya no necesitan una URL central | ⏳ |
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

### F1
- Binario único `radixd` que instala, configura, vigila y actualiza el nodo Java, con snapshots,
  una unidad systemd endurecida, un socket de administración, un servidor MCP y mensajes en
  español e inglés. Las órdenes las lista `radix-cli help`.
- La memoria del nodo Java baja unos dos tercios con un perfil más ligero; el arranque, después del
  primero, es mucho más rápido. Cifras y método:
  [F1 §4](docs/phases/F1.es.md#4-mediciones-antes-y-después).

Límites: [F1 §5](docs/phases/F1.es.md#5-limitaciones).

### F2
- Lector del *stream* del ledger con verificación de hashes y firmas; comisiones, propinas y saldos
  fungibles y no fungibles idénticos a los del nodo desde la génesis.
- Almacén del índice, indexador y *pipeline* de sincronización; un índice vacío se siembra desde la
  base de datos del nodo en un proceso hijo. Cifras: [F2 §4](docs/phases/F2.es.md#4-mediciones-antes-y-después).
- Totales de suministro de los recursos sumados de todos los eventos de acuñación y quema desde la
  génesis, iguales a los del Gateway en todos los recursos de mainnet acuñados o quemados alguna
  vez. Un nodo que ya no guarda todos los recibos responde `total_supply` desde el estado del
  recurso y omite `total_minted` y `total_burned` de los fungibles.

### F3 (en curso)
- API compatible con el Gateway en loopback, idéntica a él en las respuestas grabadas; en vivo, cada
  diferencia que queda tiene una causa con nombre, ver
  [F2 §6](docs/phases/F2.es.md#6-rutas-compatibles-con-el-gateway-que-se-completarán-en-f3). Rutas que sirve hoy:
  - `status/gateway-status`, `status/network-configuration`, `transaction/construction`
  - `state/entity/details` (cuentas, identidades, componentes, pools, validadores, account lockers,
    paquetes y recursos), `state/entity/page/{fungibles,fungible-vaults,non-fungibles,non-fungible-vaults,non-fungible-vault/ids,metadata}`
  - `state/non-fungible/{ids,data,location}`, `state/key-value-store/{keys,data}`
  - `state/package/page/{blueprints,codes}`
  - `state/account/page/{resource-preferences,authorized-depositors}`,
    `state/account-locker/page/vaults`, `state/account-lockers/touched-at`
  - `transaction/preview`, `transaction/preview-v2` (se piden al nodo; no se envía nada a la red)
  - `transaction/submit` (se entrega al nodo, y otra vez mientras aún pueda confirmarse)
  - `transaction/status` (la confirmación se pregunta al nodo, que la guarda por intent; de lo no
    confirmado solo se conocen las transacciones enviadas por este `radixd` desde que arrancó; en un nodo
    que poda, un intent más antiguo que lo que conserva sale como `Unknown`)
  - `transaction/committed-details` (se pide al nodo, con todas las opciones `opt_ins`; en un nodo que
    poda, una transacción más antigua que lo que conserva no se encuentra. `previous_value` se da en
    las dos redes, como hace el Gateway de mainnet y no el de Stokenet. Hasta la versión 344465 de
    mainnet el Gateway conserva las `manifest_classes` que daban unas reglas anteriores; aquí todas
    salen de las actuales)
  - `transaction/subintent-status` (del índice, que conserva cada subintent confirmado; un índice
    sembrado desde un nodo que poda no conoce los anteriores a lo que ese nodo conserva, y responde
    `Unknown`)
  - `transaction/account-deposit-pre-validation` (del índice)
  - `stream/transactions` (se buscan en el índice y se leen del nodo; con todos los filtros, cursores y
    opciones `opt_ins`. Solo se encuentra lo que el índice tiene marcado y el nodo no ha podado: cuando pueden
    faltar transacciones más antiguas, la cabecera `radixd-history-from` da la primera versión desde la
    que puede encontrarlas. Una página cuyos filtros coinciden pocas veces, o cuyas transacciones son muy
    grandes, puede acabar antes, con un `next_cursor` que sigue desde ahí)
  - `state/validators/list` (del índice)
  - `state/entity/page/schemas` (del índice)
  - `statistics/validators/uptime` (del índice, que suma las propuestas de cada validador época a época;
    al nodo solo se le pregunta la época de un `from_ledger_state` anterior a las rondas que conserva el
    índice. Un índice sembrado desde un nodo que poda no tiene los totales desde el génesis: la petición
    que los necesita se rechaza con un 400, nunca se responde con una parte)
  - `extensions/entities-by-role-requirement/page` y `/lookup` (del índice, que conserva cada entidad
    cuyas reglas de acceso han pedido alguna vez una insignia. Solo las tiene todas un índice hecho desde
    el génesis: uno sembrado con el estado de un nodo rechaza estas peticiones con un 400, nunca responde
    con una parte; falta rellenarlas al sembrar)
  - `extensions/resource-holders/page` (del índice, que conserva cuánto tiene cada titular de cada
    recurso, tanto si se hizo desde el génesis como si se sembró con el estado de un nodo; uno hecho
    antes de que los conservara rechaza estas peticiones con un 400. Los titulares con la misma cantidad
    van por la antigüedad de su entidad global y después por dirección, no por el número de fila interno
    del Gateway)
  - `extensions/implicit-requirements/lookup` (del índice, que conserva la primera transacción que dio a
    conocer a qué corresponde cada insignia implícita: la clave de un firmante, una entidad global, un
    *blueprint* o un paquete. Las tiene todas un índice hecho desde el génesis o sembrado con un nodo
    que conserva todos los recibos y transacciones en crudo; cualquier otro rechaza estas peticiones
    con un 400, nunca responde con una parte)
  - lecturas en versiones anteriores del ledger (`at_ledger_state`).
- Prototipo de la exportación del historial de F4, a mano (`radix-cli export run|verify`): páginas
  N10a a segmentos Parquet con manifiesto; aún no forma parte de `radixd run`
  ([modelo de amenazas](docs/security/threat-model.es.md#superficie-añadida-en-f3)).
- Falta en `state/entity/details`: enlaces dApp de doble sentido, detalles de los recursos nativos y
  estado del access controller.
