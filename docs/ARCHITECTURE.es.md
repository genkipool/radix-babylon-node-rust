# Arquitectura

[English](ARCHITECTURE.md) · [Índice de la documentación](README.es.md)

Esta página describe `radixd` tal como está hoy (Bloque A de la hoja de ruta: el nodo
Java sigue funcionando y `radixd` sustituye al Babylon Gateway a su lado). Todos los
puertos y rutas de abajo son los valores por defecto. Los ajustes de radixd están en
`radixd.toml`; los puertos del nodo Java están en el `.config` del nodo, y `radix-cli api set` los
cambia.

## Procesos

Un solo binario con dos nombres: `radixd` (el servicio) y `radix-cli` (las órdenes del operador).
`radixd run` es el servicio bajo systemd. Arranca el nodo Java como proceso hijo, lo vigila, llena
y sigue el índice y sirve las APIs.

Cómo se maneja el nodo; todo en una máquina, menos los otros nodos:

```mermaid
%%{init: {"flowchart": {"nodeSpacing": 22, "rankSpacing": 32}}}%%
flowchart TB
    ops["radix-cli, para el operador<br/>radix-cli mcp, para un agente de IA"]
    adm["radixd: socket de administración"]
    sup["radixd: supervisor y métricas<br/>arranca, para, comprueba<br/>y mide el nodo"]
    java["nodo Java<br/>fork de babylon-node"]
    peers(["otros nodos Radix"])

    ops --> adm
    adm -- "órdenes" --> sup
    sup --> java
    java <-- "P2P 30000" --> peers

    classDef radixd fill:#dbeafe,stroke:#1d4ed8,color:#0f172a
    classDef node fill:#fef3c7,stroke:#b45309,color:#0f172a
    classDef outside fill:#e5e7eb,stroke:#4b5563,color:#0f172a
    class adm,sup radixd
    class java node
    class ops,peers outside
```

Cómo se hace una respuesta, del ledger del nodo a una billetera:

```mermaid
%%{init: {"flowchart": {"nodeSpacing": 22, "rankSpacing": 32}}}%%
flowchart TB
    java["nodo Java y<br/>su ledger (RocksDB)"]
    sync["radixd: sync<br/>verifica<br/>cada página"]
    seed["siembra, proceso<br/>hijo, solo si el<br/>índice está vacío"]
    store[("índice<br/>RocksDB")]
    api["radixd: API compatible<br/>con el Gateway"]
    clients(["billeteras y dApps"])

    java -- "páginas<br/>del stream" --> sync
    java -. "solo<br/>lectura" .-> seed
    sync -- "lotes<br/>verificados" --> store
    seed -. "primeras<br/>filas" .-> store
    store -- "filas" --> api
    java <-- "simulaciones,<br/>envíos,<br/>contenido de<br/>transacciones" --> api
    api <--> clients

    classDef radixd fill:#dbeafe,stroke:#1d4ed8,color:#0f172a
    classDef node fill:#fef3c7,stroke:#b45309,color:#0f172a
    classDef outside fill:#e5e7eb,stroke:#4b5563,color:#0f172a
    class sync,seed,store,api radixd
    class java node
    class clients outside
```

Azul: `radixd` y su índice. Ámbar: el nodo Java y su ledger. Gris: quien los usa.

| Pieza y su código | Qué hace |
|---|---|
| **supervisor**<br>`crates/supervisor` | Decide cuándo arrancar, reiniciar y parar el nodo Java. Lee la salud del nodo en la System API. Al parar, espera hasta 60 s antes de matar el nodo. |
| **sync**<br>`crates/sync`<br>`crates/ledger-source`<br>`crates/stream-client` | Lee el ledger del nodo como páginas del stream N10a. La descarga, las comprobaciones y la indexación se solapan. |
| **comprobación y decodificación**<br>`crates/ledger-types`<br>`crates/ingest` | Decodifica cada recibo (SBOR) y, antes de indexar nada, comprueba que los hashes de cada página reconstruyen las raíces del ledger que declara, a partir de las ya indexadas. Las firmas de los validadores sobre esas raíces aún no se comprueban. |
| **reglas del manifiesto**<br>`crates/manifest` | Lee el manifiesto de una transacción de usuario sin ejecutarla: sus clases y las cuentas, insignias y recursos que usa, con las reglas del toolkit que consulta el Gateway. |
| **indexador**<br>`crates/indexer`<br>`crates/index-store` | Convierte los recibos verificados en un lote de filas del índice. El lote y el cursor se escriben en una sola escritura atómica de RocksDB, así que una caída nunca deja medio lote. |
| **siembra**<br>`crates/state-seed` | Llena un índice vacío desde la base del propio nodo en su versión actual ([tiempo y pico medidos en F3](phases/F3.es.md#4-mediciones-antes-y-después)), en vez de reproducir el ledger desde la génesis. Corre solo con el índice vacío, en un proceso hijo, y abre la base del nodo en solo lectura. Por qué: [ADR 0005](adr/0005-seed-from-node-db.es.md). |
| **API compatible con el Gateway**<br>`crates/api-compat` | Responde todas las rutas del Gateway con su mismo JSON: el estado del ledger, desde el índice; las simulaciones, los envíos y el contenido de las transacciones, desde el nodo ([qué pide cada ruta](phases/F3.es.md#todas-las-rutas-de-la-api-del-gateway)). |
| **administración**<br>`crates/admin-core`<br>`crates/mcp`<br>`crates/cli` | `radix-cli node restart\|stop\|start` y toda acción del servidor MCP son peticiones por el socket de administración: el servicio decide y anota cada una antes en un registro de auditoría. Las órdenes que editan ficheros (`config set`, `api set`, `update`, snapshots, `init`) actúan directamente, con los permisos de fichero del usuario que las ejecuta. |
| **configuración y textos**<br>`crates/config`<br>`crates/i18n` | `radixd.toml` guarda todos los ajustes de radixd. Cada frase que lee un operador sale de un catálogo de idioma. |
| **exportación del historial (prototipo)**<br>`crates/history-export` | `radix-cli export run` escribe el stream N10a en segmentos Parquet. Todavía no forma parte de `radixd run` (hoja de ruta, F4). |

## Puertos y sockets

Por defecto, solo el puerto P2P del nodo escucha en la red. Todo lo demás escucha en loopback
(`127.0.0.1`) o en un socket Unix.

```mermaid
flowchart LR
    net(["red"])
    here(["procesos de<br/>esta máquina"])
    p2p["30000 P2P (Java)"]
    pub["5209 API compatible con el Gateway<br/>para otras máquinas (radixd)"]
    lj["127.0.0.1, nodo Java<br/>3333 Core API<br/>3334 System API<br/>3335 Prometheus<br/>3336 Engine State API"]
    lr["127.0.0.1, radixd<br/>5208 API compatible con el Gateway<br/>3338 métricas"]
    sock["/run/radixd/admin.sock<br/>socket Unix, modo 0600 (radixd)"]
    net <--> p2p
    net -. "solo con<br/>public_http = true" .-> pub
    here --> lj
    here --> lr
    here --> sock

    classDef radixd fill:#dbeafe,stroke:#1d4ed8,color:#0f172a
    classDef node fill:#fef3c7,stroke:#b45309,color:#0f172a
    classDef outside fill:#e5e7eb,stroke:#4b5563,color:#0f172a
    class pub,lr,sock radixd
    class p2p,lj node
    class net,here outside
```

| Escucha y su dirección por defecto | Quién la usa y si se puede abrir a la red |
|---|---|
| **P2P (Java)**<br>`0.0.0.0:30000` | **La usa:** otros nodos Radix<br>**Se puede abrir:** es la única escucha pensada para la red. |
| **Core API (Java)**<br>`127.0.0.1:3333` | **La usa:** `radixd` (páginas del stream, simulaciones, envíos, transacciones) y `radix-cli` (al hacer un snapshot y al exportar la historia)<br>**Se puede abrir:** sí: `radix-cli api set` con `--yes`, después de decir qué expone la API. `radix-cli api` muestra dónde escucha cada API. |
| **System API (Java)**<br>`127.0.0.1:3334` | **La usa:** `radixd` (la salud del nodo, y si va a la par de la red) y `radix-cli` (revisiones, identidad del nodo, actualizaciones, snapshots y lo que pide un agente de IA)<br>**Se puede abrir:** sí, igual que la anterior. |
| **Prometheus (Java)**<br>`127.0.0.1:3335` | **La usa:** `radixd` (la añade a sus métricas) y `radix-cli` (el informe de `doctor` y lo que pregunta un agente de IA)<br>**Se puede abrir:** sí, igual que la anterior. |
| **Engine State API (Java)**<br>`127.0.0.1:3336` | **La usa:** nada de radixd; herramientas que leen el estado actual del ledger<br>**Se puede abrir:** sí, igual que la anterior. |
| **API compatible con el Gateway**<br>`127.0.0.1:5208` (`[index] api_bind`) | **La usa:** billeteras, dApps y herramientas de esta máquina<br>**Se puede abrir:** esta dirección, no: la comprobación de la configuración rechaza cualquiera que no sea loopback. Para otras máquinas está la siguiente. |
| **API compatible con el Gateway para otros**<br>cerrada; `[::]:5209` (`[public] bind`) con `public_http = true` | **La usa:** billeteras, dApps y proxies inversos de otras máquinas<br>**Se puede abrir:** sí: eso es lo que hace `public_http`. Cada cliente tiene una [parte del trabajo](guides/configuration.es.md#public-la-api-para-otras-máquinas). HTTPS con tu certificado; sin él, sin cifrar. |
| **métricas**<br>`127.0.0.1:3338` (`[metrics] bind`) | **La usa:** Prometheus de esta máquina<br>**Se puede abrir:** todavía no: solo loopback hasta que el punto de métricas pueda pedir un token. |
| **socket de administración**<br>`/run/radixd/admin.sock` | **La usa:** `radix-cli`, `radix-cli mcp`<br>**Se puede abrir:** no. Es un socket Unix: nunca está en la red. Modo 0600; la identidad de quien llama la da el núcleo (`SO_PEERCRED`). |

Los límites de cada escucha (conexiones, tamaño de petición, hilos de lectura) y por qué se
cumplen están en el [modelo de amenazas](security/threat-model.es.md).

## Del ledger a una respuesta de la API

```mermaid
flowchart TB
    java["nodo Java"]
    sync["radixd: sync<br/>comprueba cada página"]
    store[("índice<br/>RocksDB")]
    api["radixd: API"]
    client(["billetera o dApp"])

    sync -- "1. pide desde<br/>su cursor" --> java
    java -- "2. página de<br/>transacciones" --> sync
    sync -- "3. un lote atómico:<br/>filas y cursor" --> store
    client -- "4. petición" --> api
    api -- "5. lee filas en<br/>esa versión" --> store
    api -- "6. JSON" --> client

    classDef radixd fill:#dbeafe,stroke:#1d4ed8,color:#0f172a
    classDef node fill:#fef3c7,stroke:#b45309,color:#0f172a
    classDef outside fill:#e5e7eb,stroke:#4b5563,color:#0f172a
    class sync,store,api radixd
    class java node
    class client outside
```

1. `sync` pide al nodo la página siguiente desde su cursor (como mucho 1000 transacciones por
   página).
2. Una página solo se usa si empieza donde se pidió, no tiene huecos, no pasa del tope de tamaño y
   sus hashes reconstruyen las raíces del ledger que declara. De una página rechazada no se guarda
   nada; el rechazo se informa (una vez por hora mientras se repite).
3. El indexador escribe las filas de la página y el cursor nuevo en un solo lote atómico.
4. Esta petición se responde solo con el índice; [algunas rutas preguntan también al nodo](phases/F3.es.md#todas-las-rutas-de-la-api-del-gateway). Una petición puede pedir un punto pasado del ledger
   (`at_ledger_state`: una versión de estado, una época y ronda, una época o una hora); el índice
   guarda una fila por ronda de consenso para encontrar la versión de estado que corresponde, dentro
   de las últimas 8 000 000 de versiones ([F2 §2](phases/F2.es.md#2-qué-se-ha-hecho)); los puntos
   más antiguos se rechazan.

## Dónde viven los datos

| Datos y su ruta por defecto | Dueño, y si contiene secretos |
|---|---|
| **ledger del nodo**<br>la fija `init` o se importa de babylon-nodecli | **Dueño:** usuario del nodo<br>**Secretos:** no (ledger público). |
| **clave del nodo**<br>`work/keystore.ks` en la carpeta del nodo que crea `init` (junto a `node.config` si la creó un `init` anterior); un nodo importado conserva la suya | **Dueño:** usuario del nodo<br>**Secretos:** sí. Su contraseña se lee en cada arranque (`systemd-ask-password` o un fichero de credenciales) y nunca se escribe en `radixd.toml`, en los registros ni en las métricas. |
| ***releases* del nodo**<br>`dist` en la carpeta del nodo, o una carpeta de root junto a la de estado de radixd ([cuándo](security/threat-model.es.md#ficheros-que-edita-root)) | **Dueño:** root<br>**Secretos:** no. |
| **índice**<br>`/var/lib/radixd/index` | **Dueño:** usuario del nodo, modo 0700 bajo systemd<br>**Secretos:** no (datos públicos del ledger). |
| **registro de auditoría**<br>`/var/lib/radixd/admin-audit.jsonl` | **Dueño:** usuario del nodo<br>**Secretos:** no; anota quién pidió cada acción. |
| **configuración**<br>`radixd.toml` | **Dueño:** el operador<br>**Secretos:** no: los secretos van en ficheros de credenciales, nunca en el TOML. |

## El fork del nodo Java

En el Bloque A, `radixd` ejecuta un fork pequeño de `babylon-node` v1.4.x, guardado en las ramas
`radixd-f1` y `radixd-f2` de [genkipool/babylon-node](https://github.com/genkipool/babylon-node).
Aún no hay versiones publicadas del fork: [se compila](https://github.com/genkipool/babylon-node/blob/radixd-f2/docs/guides/build.es.md)
desde `radixd-f2` y el resultado se pasa a `radix-cli init --dist=DIR`, que rechaza un `DIR` al que le
falte `bin/core` o `libcorerust.so`. `init --version=…` descarga en cambio la versión oficial.

- **La ruta del *stream* N10a, `/core/stream/ledger-transactions` ([ADR
  0003](adr/0003-n10a-stream.es.md)).** Es la única fuente del índice. Sin él (versión oficial):
  el índice no puede seguir el ledger: `init --version` lo apaga; tras `update apply` a una
  versión oficial se para: hay que poner `index.enabled = false`.
- **`RADIX_NODE_KEYSTORE_PASSWORD_FILE`.** El nodo lee la contraseña de la clave del fichero de
  credencial, así que la contraseña nunca está en su entorno (`[java] keystore_password_file`).
  Sin él (versión oficial): dejar esa clave sin poner: `radixd` pasa la contraseña al nodo en su
  entorno.
- **Una caché validada de las actualizaciones de protocolo y la consulta de la IP externa fuera
  del arranque.** Arranque, después del primero, mucho más rápido ([F1
  §4](phases/F1.es.md#4-mediciones-antes-y-después)). Sin él (versión oficial): el nodo arranca
  tan despacio como antes.
- **El WAL donde lo lee la versión oficial.** Cada versión abre la base de datos de la otra,
  podada o no ([qué se ha
  probado](https://github.com/genkipool/babylon-node/blob/radixd-f2/docs/guides/return-to-the-official-node.es.md)).
- **Poda del historial, que solo actúa si el operador la configura y además da permiso, con
  `history_pruning_status.json`.** Espacio en disco; `radix-cli storage status` muestra el avance.
  Sin él (versión oficial): el nodo conserva todo su historial.

Todos los cambios, los ajustes que traen y cómo volver al nodo oficial están en la página del propio
fork, [Qué cambia este fork](https://github.com/genkipool/babylon-node/blob/radixd-f2/docs/radixd-fork.es.md).

`radix-cli update apply` instala versiones oficiales, que sustituyen al fork hasta que se vuelva a
compilar sobre esa versión; `update check` lo avisa.

## Por qué está hecho así

Las [decisiones de arquitectura](adr/README.es.md) explican por qué `radixd` está hecho así. Hay una
página por decisión: qué se eligió, qué otras opciones se descartaron y qué inconvenientes tiene.

## Qué cambia en las fases siguientes

- F4–F7 (Bloque A): historial en Parquet, conexiones iroh y clientes que no necesitan una URL
  central. Ver la [hoja de ruta](../ROADMAP.es.md).
- F8–F13 (Bloque B): el nodo Java se sustituye, pieza a pieza, por Rust dentro del mismo proceso
  `radixd`. La línea de órdenes, la configuración y los datos no cambian. F14 añade iroh/QUIC
  entre nodos Rust.
