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

```mermaid
flowchart TB
    peers(["otros nodos Radix"])
    subgraph host["Una máquina, usuario del nodo"]
        ops["radix-cli, para el operador<br/>radix-cli mcp, para un agente de IA"]
        adm["radixd: socket de administración"]
        sup["radixd: supervisor y métricas<br/>arranca, para, comprueba y mide el nodo"]
        java["nodo Java<br/>fork de babylon-node"]
        db[("ledger del nodo<br/>RocksDB")]
        sync["radixd: sync<br/>verifica cada página"]
        seed["siembra<br/>proceso hijo, solo si<br/>el índice está vacío"]
        store[("índice<br/>RocksDB")]
        api["radixd: API compatible con el Gateway"]
    end
    clients(["billeteras y dApps"])

    peers <-- "P2P 30000" --> java
    ops --> adm
    adm -- "órdenes" --> sup
    sup --> java
    java --> db
    java -- "páginas del stream" --> sync
    sync -- "lotes verificados" --> store
    db -. "solo lectura" .-> seed
    seed -. "primeras filas de un índice vacío" .-> store
    store -- "filas" --> api
    java <-- "simulaciones, envíos,<br/>contenido de transacciones" --> api
    api <--> clients

    classDef radixd fill:#dbeafe,stroke:#1d4ed8,color:#0f172a
    classDef node fill:#fef3c7,stroke:#b45309,color:#0f172a
    classDef outside fill:#e5e7eb,stroke:#4b5563,color:#0f172a
    class adm,sup,sync,seed,store,api radixd
    class java,db node
    class peers,ops,clients outside
    style host fill:none,stroke:#6b7280
```

Azul: `radixd` y su índice. Ámbar: el nodo Java y su ledger. Gris: quien los usa.

| Pieza | Código | Qué hace |
|---|---|---|
| supervisor | `crates/supervisor` | Decide cuándo arrancar, reiniciar y parar el nodo Java. Lee la salud del nodo en la System API. Al parar, espera hasta 60 s antes de matar el nodo. |
| sync | `crates/sync`, `crates/ledger-source`, `crates/stream-client` | Lee el ledger del nodo como páginas del stream N10a. La descarga, las comprobaciones y la indexación se solapan. |
| comprobación y decodificación | `crates/ledger-types`, `crates/ingest` | Decodifica cada recibo (SBOR) y comprueba cada página con las pruebas firmadas por los validadores antes de indexar nada. |
| reglas del manifiesto | `crates/manifest` | Lee el manifiesto de una transacción de usuario sin ejecutarla: sus clases y las cuentas, insignias y recursos que usa, con las reglas del toolkit que consulta el Gateway. |
| indexador | `crates/indexer`, `crates/index-store` | Convierte los recibos verificados en un lote de filas del índice. El lote y el cursor se escriben en una sola escritura atómica de RocksDB, así que una caída nunca deja medio lote. |
| siembra | `crates/state-seed` | Llena un índice vacío desde la base del propio nodo en su versión actual ([tiempo y pico medidos en F3](phases/F3.es.md#4-mediciones-antes-y-después)), en vez de reproducir el ledger desde la génesis. Corre solo con el índice vacío, en un proceso hijo, y abre la base del nodo en solo lectura. Por qué: [ADR 0005](adr/0005-seed-from-node-db.es.md). |
| API compatible con el Gateway | `crates/api-compat` | Responde todas las rutas del Gateway con su mismo JSON: el estado del ledger, desde el índice; las simulaciones, los envíos y el contenido de las transacciones, desde el nodo ([qué pide cada ruta](phases/F3.es.md#todas-las-rutas-de-la-api-del-gateway)). |
| administración | `crates/admin-core`, `crates/mcp`, `crates/cli` | `radix-cli node restart\|stop\|start` y toda acción del servidor MCP son peticiones por el socket de administración: el servicio decide y anota cada una antes en un registro de auditoría. Las órdenes que editan ficheros (`config set`, `api set`, `update`, snapshots, `init`) actúan directamente, con los permisos de fichero del usuario que las ejecuta. |
| configuración y textos | `crates/config`, `crates/i18n` | `radixd.toml` guarda todos los ajustes de radixd. Cada frase que lee un operador sale de un catálogo de idioma. |
| exportación del historial (prototipo) | `crates/history-export` | `radix-cli export run` escribe el stream N10a en segmentos Parquet. Todavía no forma parte de `radixd run` (hoja de ruta, F4). |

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

| Escucha | Por defecto | Quién la usa | ¿Se puede abrir a la red? |
|---|---|---|---|
| P2P (Java) | `0.0.0.0:30000` | otros nodos Radix | Es la única escucha pensada para la red. |
| Core API (Java) | `127.0.0.1:3333` | `radixd` (páginas del stream, simulaciones, envíos, transacciones) | Sí: `radix-cli api set` con `--yes`, después de decir qué expone la API. `radix-cli api` muestra dónde escucha cada API. |
| System API (Java) | `127.0.0.1:3334` | `radixd` (salud) | Sí, igual que la anterior. |
| Prometheus (Java) | `127.0.0.1:3335` | `radixd` la añade a sus métricas | Sí, igual que la anterior. |
| Engine State API (Java) | `127.0.0.1:3336` | nada de radixd; herramientas que leen el estado actual del ledger | Sí, igual que la anterior. |
| API compatible con el Gateway | `127.0.0.1:5208` (`[index] api_bind`) | billeteras, dApps y herramientas de esta máquina | Esta dirección, no: la comprobación de la configuración rechaza cualquiera que no sea loopback. Para otras máquinas está la siguiente. |
| API compatible con el Gateway para otros | cerrada; `[::]:5209` (`[public] bind`) con `public_http = true` | billeteras, dApps y proxies inversos de otras máquinas | Sí: eso es lo que hace `public_http`. Cada cliente tiene una [parte del trabajo](guides/configuration.es.md#public-la-api-para-otras-máquinas). HTTPS con tu certificado; sin él, sin cifrar. |
| métricas | `127.0.0.1:3338` (`[metrics] bind`) | Prometheus de esta máquina | Todavía no: solo loopback hasta que el punto de métricas pueda pedir un token. |
| socket de administración | `/run/radixd/admin.sock` | `radix-cli`, `radix-cli mcp` | No. Es un socket Unix: nunca está en la red. Modo 0600; la identidad de quien llama la da el núcleo (`SO_PEERCRED`). |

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
    java -- "2. página con<br/>pruebas firmadas" --> sync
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
   coincide con las pruebas firmadas por los validadores. De una página rechazada no se guarda
   nada; el rechazo se informa (una vez por hora mientras se repite).
3. El indexador escribe las filas de la página y el cursor nuevo en un solo lote atómico.
4. Esta petición se responde solo con el índice; [algunas rutas preguntan también al nodo](phases/F3.es.md#todas-las-rutas-de-la-api-del-gateway). Una petición puede pedir un punto pasado del ledger
   (`at_ledger_state`: una versión de estado, una época y ronda, una época o una hora); el índice
   guarda una fila por ronda de consenso para encontrar la versión de estado que corresponde, dentro
   de las últimas 1 000 000 de versiones ([F2 §2](phases/F2.es.md#2-qué-se-ha-hecho)); los puntos
   más antiguos se rechazan.

## Dónde viven los datos

| Datos | Ruta por defecto | Dueño | ¿Contiene secretos? |
|---|---|---|---|
| ledger del nodo | la fija `init` o se importa de babylon-nodecli | usuario del nodo | No (ledger público). |
| clave del nodo | `work/keystore.ks` en la carpeta del nodo que crea `init` (junto a `node.config` si la creó un `init` anterior); un nodo importado conserva la suya | usuario del nodo | Sí. Su contraseña se lee en cada arranque (`systemd-ask-password` o un fichero de credenciales) y nunca se escribe en `radixd.toml`, en los registros ni en las métricas. |
| *releases* del nodo | `dist` en la carpeta del nodo, o una carpeta de root junto a la de estado de radixd ([cuándo](security/threat-model.es.md#ficheros-que-edita-root)) | root | No. |
| índice | `/var/lib/radixd/index` | usuario del nodo, modo 0700 bajo systemd | No (datos públicos del ledger). |
| registro de auditoría | `/var/lib/radixd/admin-audit.jsonl` | usuario del nodo | Sin secretos; anota quién pidió cada acción. |
| configuración | `radixd.toml` | el operador | No: los secretos van en ficheros de credenciales, nunca en el TOML. |

## El fork del nodo Java

En el Bloque A, `radixd` ejecuta un fork pequeño de `babylon-node` v1.4.x, guardado en las ramas
`radixd-f1` y `radixd-f2` de [genkipool/babylon-node](https://github.com/genkipool/babylon-node).
Aún no hay versiones publicadas del fork: se compila desde `radixd-f2` y el resultado se pasa a
`radix-cli init --dist=DIR`. `init --version=…` descarga en cambio la versión oficial.

Se compila como lo hace el propio `Dockerfile` del fork (Java 17 y Rust):

```sh
git clone -b radixd-f2 https://github.com/genkipool/babylon-node && cd babylon-node
SKIP_NATIVE_RUST_BUILD=TRUE ./gradlew clean build -x test     # core/build/distributions/*.zip
(cd core-rust && cargo build --release)                        # core-rust/target/release/libcorerust.so
```

Descomprime el zip en `DIR` de modo que exista `DIR/bin/core`, copia `libcorerust.so` en `DIR` junto
a `bin/` y pasa `--dist=DIR`. `init` rechaza un `DIR` al que le falte alguno de los dos.

| Qué añade el fork | Para qué | Sin él (versión oficial) |
|---|---|---|
| La ruta del *stream* N10a, `/core/stream/ledger-transactions` con pruebas ([ADR 0003](adr/0003-n10a-stream.es.md)) | Es la única fuente del índice | El índice no puede seguir el ledger: `init --version` lo apaga; tras `update apply` a una versión oficial, hay que poner `index.enabled = false` |
| `RADIX_NODE_KEYSTORE_PASSWORD_FILE` | El nodo lee la contraseña de la clave del fichero de credencial, así que la contraseña nunca está en su entorno (`[java] keystore_password_file`) | Dejar esa clave sin poner: `radixd` pasa la contraseña al nodo en su entorno |
| Una caché validada de las actualizaciones de protocolo y la consulta de la IP externa fuera del arranque | Arranque, después del primero, mucho más rápido ([F1 §4](phases/F1.es.md#4-mediciones-antes-y-después)) | El nodo arranca tan despacio como antes |
| El WAL donde lo lee la versión oficial | Cada versión abre la base de datos de la otra (sin probar si su historial se ha podado) | — |
| Poda del historial, que solo actúa si el operador la configura y además da permiso, con `history_pruning_status.json` | Espacio en disco; `radix-cli storage status` muestra el avance | El nodo conserva todo su historial |

Todos los cambios, los ajustes que traen y cómo volver al nodo oficial están en la página del propio
fork, [Qué cambia este fork](https://github.com/genkipool/babylon-node/blob/radixd-f2/docs/radixd-fork.es.md).

`radix-cli update apply` instala versiones oficiales, que sustituyen al fork hasta que se vuelva a
compilar sobre esa versión; `update check` lo avisa.

## Por qué está hecho así

Cada elección que da forma a esta página, con las alternativas descartadas y lo que cuesta, es un
[registro de decisión de arquitectura](adr/README.es.md).

## Qué cambia en las fases siguientes

- F4–F7 (Bloque A): historial en Parquet, conexiones iroh y clientes que no necesitan una URL
  central. Ver la [hoja de ruta](../ROADMAP.es.md).
- F8–F13 (Bloque B): el nodo Java se sustituye, pieza a pieza, por Rust dentro del mismo proceso
  `radixd`. La línea de órdenes, la configuración y los datos no cambian. F14 añade iroh/QUIC
  entre nodos Rust.
