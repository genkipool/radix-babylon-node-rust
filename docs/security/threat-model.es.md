# Modelo de amenazas

[English](threat-model.md) · [Seguridad](../../SECURITY.es.md)

## F1 — superficie actual

`radixd` supervisa el nodo Java oficial y le añade una CLI de operación, un socket de
administración y un servidor MCP. Cada entrada siguiente indica quién puede alcanzarla y qué
impide su abuso.

| Entrada | Quién la controla | Tratamiento | Pruebas |
|---|---|---|---|
| `radixd.toml` | el operador (o quien pueda escribir en el directorio de configuración) | analizado con `toml`, claves y valores desconocidos rechazados, versión de esquema comprobada; los valores nunca llegan a una shell ni ejecutan nada | fuzz (`config/src/fuzz_tests.rs`) |
| entorno `RADIXD_<SECCIÓN>__<CLAVE>` | el operador, systemd, contenedores | solo se aceptan claves conocidas; los errores nombran la variable, nunca su valor | unitarias |
| línea de comandos | el usuario local | conjunto fijo de órdenes; órdenes desconocidas salen con código 2; las acciones que abren APIs a la red o sustituyen datos piden `--yes` | unitarias, integración |
| socket de administración `radix/admin/1` | procesos locales que puedan abrir el socket | creado con permisos `0600` (solo el usuario del nodo y root); el uid/pid del llamante vienen del kernel (`SO_PEERCRED`), nunca de la petición; cada cliente tiene una línea de como máximo 4 KiB y 200 ms en total para enviarla; el socket nunca espera por un cliente (conexiones no bloqueantes, cada pasada lee solo lo que ha llegado, siempre se responde una línea completa y se mantienen como máximo 64 conexiones sin terminar descartando la más antigua primero), de modo que clientes lentos, por muchos que sean, no retrasan la supervisión: con 32 clientes goteando `status` responde en 1 ms y SIGTERM detiene `radixd` en 0,11 s (`tests/memory_budget.rs`, `bench/probes/admin_slow_clients.py`); forma exacta comprobada; los ajustes son peligrosos salvo los de la lista permitida, y los peligrosos requieren root; cada acción se añade a un registro de auditoría `0600` **antes** de ejecutarse y se rechaza si esa escritura falla; el registro rota a los 8 MiB conservando un archivo anterior, para que una inundación de peticiones rechazadas no llene el disco | fuzz (`admin-core/src/fuzz_tests.rs`), unitarias, integración (`tests/actions.rs`) |
| MCP por stdio | el agente de IA lanzado por el operador | líneas limitadas a 64 KiB y argumentos a 1 KiB; las herramientas de lectura devuelven solo conteos y resúmenes (sin direcciones de pares); las herramientas de acción solo *piden* al socket de administración (`config_set` solo se ofrece donde `radixd` puede escribir `radixd.toml`), de modo que el servicio aplica los mismos niveles y auditoría que para la CLI | fuzz (`mcp/src/fuzz_tests.rs`), inspector oficial de MCP |
| escucha de métricas (TCP) | procesos locales (loopback) y páginas web a través del navegador | solo loopback: cualquier otra dirección de escucha se rechaza al validar la configuración; cabecera de petición acotada a 8 KiB y con 2 s en total (hasta F2 los 2 s eran por lectura, así que un cliente que mandaba un byte cada 1,5 s ocupaba el único hilo y una lectura de métricas esperó 42 s); cada conexión tiene su hilo, como mucho 16 a la vez, las demás se cierran al instante; la misma comprobación de `Host` que la API (`[metrics] hosts`, abajo), así que una página con *DNS rebinding* no puede leerlas; sirve solo contadores, nunca configuración ni secretos | unitarias, pruebas de cliente lento y de tope de conexiones (`cli/src/metrics_server.rs`) |
| descargas HTTPS (`init`, `update`, `snapshot fetch`) | el servidor de *releases* o quien publique un snapshot | `curl` limitado a `--proto =https` (y `file:` para snapshots locales), TLS ≥ 1.2; las versiones del nodo se comprueban contra sumas sha256 compiladas en `radix-cli`; el JSON de *releases* y los manifiestos de snapshot se tratan como texto no confiable | fuzz (`cli/src/parser_fuzz_tests.rs`) |
| archivo de snapshot | quien lo haya publicado | sha256 verificado antes de usarlo; listado antes de descomprimir y rechazado si alguna entrada sale de `state_manager/` (rutas absolutas, `..`); descomprimido con `--no-same-owner`; nunca incluye pares, `safety_store`, claves ni ajustes; la base anterior se conserva y se restaura si el nodo no vuelve sano | fuzz, unitarias, prueba en VM |
| contraseña del keystore | el operador en cada arranque | leída mediante `systemd-ask-password` o un fichero de credencial; nunca en `radixd.toml`, logs, métricas ni `status`; nunca como argumento. Por defecto llega al nodo oficial de la única forma que este lee, en su entorno (`RADIX_NODE_KEYSTORE_PASSWORD`), legible por el usuario del nodo y root en `/proc/<pid>/environ`; con `[java] keystore_password_file = true` y el nodo del fork se pasa como ruta al fichero de credencial (`RADIX_NODE_KEYSTORE_PASSWORD_FILE`), de modo que no aparece en ningún entorno. El servicio desactiva los volcados de núcleo (`LimitCORE=0`) para que un fallo no la escriba en disco | unitarias, integración |
| el propio servicio (`radixd systemd unit`, `init`) | un nodo o proceso `radixd` comprometido | corre con el usuario del nodo (`init` crea uno propio; `import`, el modo de ledger compartido y un `--user` existente reutilizan uno, por lo que `RemoveIPC=true`, que borra todos los objetos IPC System V y POSIX del usuario en cada parada, solo se activa cuando el usuario es exclusivo del nodo: creado por `init`, o `systemd unit --exclusive-user`), sin capacidades (`CapabilityBoundingSet=` vacío), `NoNewPrivileges`, `ProtectSystem=strict` con `ReadWritePaths` solo al ledger, la carpeta de trabajo del nodo, el archivo de datos de clases, el registro de auditoría y la carpeta de `radixd.toml`, `/tmp` y dispositivos privados, kernel, reloj, nombre de máquina, logs y `/proc` de otros ocultos, solo llamadas al sistema nativas de `@system-service`, familias de direcciones limitadas a unix, IPv4, IPv6 y netlink, `MemoryMax=90%`, sin volcados de núcleo; `systemd-analyze security` puntúa 1,6 (antes 7,5), con o sin `RemoveIPC`. `MemoryDenyWriteExecute` y `ProcSubset=pid` se omiten porque la JVM los necesita | unitarias (`systemd_cmd_tests.rs`, `RemoveIPC` en `init_cmd_tests.rs` e `init_shared_tests.rs`), probado en nodo de laboratorio |
| `.config` y fichero de entorno del nodo | el operador | leídos solo para rutas y puertos; `import` lee la unidad creada por `babylon-nodecli` sin ejecutarla | unitarias |
| ruta de *stream* de la Core API (N10a, fork) | clientes de la Core API (loopback por defecto) | tamaño de página 1–1000 y tope de bytes; historial podado responde 410 con la primera versión almacenada | diferencial en vivo frente al *stream* oficial, fuzzing de peticiones |
| base de datos del ledger (fork) | el nodo | el *write-ahead log* se mantiene donde la compilación oficial lo reproduce, de modo que cualquiera de las dos compilaciones puede abrir la base de la otra sin perder escrituras; `radixd` también devuelve a su sitio antes de cada arranque y snapshot los logs que una compilación anterior del fork dejó en `state_manager/wal` | pruebas de interoperabilidad de RocksDB (fork), integración (`tests/wal_layout.rs`) |

No expuesto en F1: sin escucha en interfaces públicas por defecto, sin MCP remoto, sin iroh. Las
acciones peligrosas (acortar historial, claves, binarios, HTTP público) solo se ofrecen a root en
la CLI local hasta que exista aprobación con wallet (prevista para F5).

## F2 — superficie añadida

F2 añade el índice propio de `radixd` sobre el ledger y una API HTTP compatible con el Gateway
servida desde él.

| Entrada | Quién la controla | Tratamiento | Pruebas |
|---|---|---|---|
| API compatible con el Gateway (`[index] api_bind`) | procesos locales y páginas web a través del navegador (abajo) | solo loopback: cualquier otra dirección se rechaza al comprobar la configuración; rutas de solo lectura sobre datos públicos del ledger, ninguna escribe; como mucho 1024 conexiones, 64 por dirección salvo las de esta máquina (los clientes locales comparten una dirección de loopback, así que ahí un límite por dirección sería uno solo para todos), cerradas tras 30 s sin tráfico, y la cabecera de una petición debe llegar entera en 30 s (como Kestrel, el servidor del Gateway; antes `axum::serve` no ponía temporizador, así que el límite de hyper estaba apagado y un cliente que mandaba un byte cada 2 s seguía conectado para siempre); toda respuesta lleva `X-Content-Type-Options: nosniff`; los cuerpos los lee un puerto del lector JSON del Gateway de referencia (anidamiento máximo 32) | rutas comparadas con el Gateway de mainnet (respuestas grabadas en cada pasada de QA), fuzzing por mutación del lector de cuerpos (`api-compat/src/newtonsoft/fuzz_tests.rs`), pruebas de cabecera lenta, conexiones locales y cierre (`api-compat/src/serve_tests.rs`, `guard_tests.rs`) |
| páginas web en el navegador del operador | cualquier sitio que visite | una página puede enviar un POST «simple» entre sitios (`text/plain`; el Gateway de referencia también lo acepta), pero `radixd` no envía cabeceras CORS, así que la página no puede leer la respuesta. Contra el *DNS rebinding* (una página en un nombre que apunta a 127.0.0.1 es del mismo origen y podría leer), solo se responde si `Host` es esta máquina (`localhost`, `*.localhost`, una dirección de loopback) o un nombre que el operador pone en `[index] api_hosts` (`[metrics] hosts` para las métricas; `"*"` desactiva la comprobación); cualquier otro recibe 403 antes de llegar a ninguna ruta, también durante la siembra. Riesgo residual: una página aún puede enviar peticiones que gastan CPU, dentro de los límites de conexiones y de los hilos de lectura de la API (`[index] api_read_threads`, por defecto la mitad de los núcleos de la máquina), así que no puede quitarle la CPU al nodo | unitarias (`admin-core/src/host_tests.rs`), HTTP de punta a punta (`cli/src/index_service_tests.rs`), configuración (`index.api_hosts` rechazado si no son nombres de máquina) |
| páginas del *stream* N10a (seguimiento) | la Core API del nodo, o quien responda en su dirección | cada página se comprueba antes de usarla: empieza donde se pidió, sin huecos, bajo el tope anunciado, siguiente página exactamente cuando queda alguna, tope de tamaño; una página de una compilación anterior del nodo (hex) se nombra como tal; el SBOR se decodifica y se comprueba con las pruebas firmadas; una página rechazada se avisa (una vez por hora mientras se repite) y no se guarda nada de ella | unitarias (`ledger-source`), fuzzing de recibos (`ingest/src/fuzz_tests.rs`), páginas reales de mainnet |
| base de datos del nodo, leída por la siembra | el nodo | se abre como secundaria de RocksDB de solo lectura, con sus ficheros auxiliares en un directorio de `radixd` que se borra al acabar; la siembra corre en un proceso hijo (`radixd index-seed`) que muere con `radixd run` (señal por muerte del padre, y comprueba el pid de su padre antes de empezar), así que su memoria vuelve al sistema al terminar | integración con el corpus de mainnet (`real-data-tests.sh`), pruebas del proceso hijo |
| directorio del índice | `radixd` (el usuario del servicio) | solo datos públicos del ledger, ningún secreto; con la unidad de systemd está dentro de `StateDirectory` con modo 0700; una siembra cortada no deja cursor, y el siguiente arranque borra sus filas antes de volver a sembrar | unitarias (`index-store`), pruebas del servicio |
| *write-ahead logs* del nodo (los mueve `radixd`) | `radixd` | no se mueve nada mientras otro proceso tenga el `LOCK` de la base (un nodo en marcha); `run` y `snapshot` lo dicen en su lugar | unitarias con un proceso hijo que tiene el cerrojo, integración (`tests/wal_layout.rs`) |

## Fuzzing: cómo se hace en F1

Los analizadores controlados por un atacante se someten a pruebas deterministas de mutación que
corren en cada pasada de QA con la toolchain estable fijada: entradas válidas mutadas byte a byte
(estructura JSON insertada, pasos de ruta, números extremos, no ASCII), 20 000 casos por analizador
por defecto y más con `RADIXD_FUZZ_CASES`, comprobando que nada entra en pánico y que todo lo
aceptado cumple sus invariantes. Cubierto: `radixd.toml` y sus sobrescrituras, el manejador
JSON-RPC de MCP, la línea de petición del socket de administración, el manifiesto y listado de
archivos de snapshot, la punta de la Core API y el JSON de *releases*.

`cargo-fuzz` guiado por cobertura (libFuzzer) necesita una toolchain nightly y no es hermético, por
lo que no es puerta bloqueante en F1. Se añade como tarea programada junto a las pruebas de
mutación con el primer analizador de bytes binarios más grandes: la decodificación SBOR del *stream*
N10a en F2 (`ingest`), donde la mutación determinista cubre menos del espacio de entrada.

**F2, hecho:** `fuzz/` tiene tres objetivos de libFuzzer, que corren cada mes en CI 10 min cada
uno y a mano con `scripts/qa/fuzz.sh`: `receipt` (el SBOR de un recibo o de sus identificadores, y
luego cada dato que `ingest` saca de él y cada decodificador de bytes sobre cada *substate* que
escribe), `substate` (los bytes de un *substate* directamente a esos decodificadores) y `page` (una
página de `/stream/ledger-transactions`). Cada corpus empieza con las páginas reales de mainnet de
`testdata/mainnet` (18 páginas, 23 100 recibos, identificadores y transacciones). Primera pasada
(2026-12-17, 60 s cada uno): 270 000 recibos, 4 millones de *substates* y 2 900 páginas, sin
hallazgos; un `panic!` puesto a propósito en `fungible_vault_amount` se encontró antes del minuto.
`ingest` también corre bajo Miri (`scripts/qa/miri.sh`, sin comportamiento indefinido en sus 56
pruebas que no leen el corpus zstd) y su aritmética de saldos bajo Kani.

En F2 las mismas pruebas deterministas cubren las páginas N10a (`ledger-source`), los recibos y
los *substates* y eventos que contienen (`ingest`) y los cuerpos de petición de la API compatible
con el Gateway (`api-compat`, 1 000 000 de casos comprobados en 33 s); los objetivos guiados por
cobertura de arriba corren además de ellas.

## Reglas vigentes desde ahora

- Nunca secretos en `radixd.toml`, logs, métricas ni `status`.
- `unsafe` prohibido en todo el workspace; cualquier excepción lleva presupuesto y nota `SAFETY:`.
- Todo lector de bytes controlados por un atacante tiene objetivo de fuzzing antes de publicarse.
- Toda acción que cambia el nodo la decide el servicio y queda auditada antes de ejecutarse.
