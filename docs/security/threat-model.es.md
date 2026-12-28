# Modelo de amenazas

[English](threat-model.md) · [Documentación](../README.es.md) · [Seguridad](../../SECURITY.es.md)

Para revisores de seguridad y operadores: cada entrada de `radixd`, quién la controla, qué impide
su abuso y qué prueba lo demuestra. Las que tienen muchos límites van en corto en la
lista, con el detalle en una sección debajo.

## Superficie de F1

`radixd` supervisa el nodo Java de Babylon (la versión oficial o el
[fork](../ARCHITECTURE.es.md#el-fork-del-nodo-java) de este proyecto) y le añade una CLI de
operación, un socket de administración y un servidor MCP.

- **`radixd.toml`.** La controla: el operador (o quien pueda escribir en el directorio de
  configuración).
  - Tratamiento: analizado con `toml`, claves y valores desconocidos rechazados, versión de
    esquema comprobada; los valores nunca llegan a una shell ni ejecutan nada.
  - Pruebas: fuzz (`config/src/fuzz_tests.rs`).
- **entorno `RADIXD_<SECCIÓN>__<CLAVE>`.** La controla: el operador, systemd, contenedores.
  - Tratamiento: solo se aceptan claves conocidas; los errores nombran la variable, nunca su
    valor.
  - Pruebas: unitarias.
- **línea de comandos.** La controla: el usuario local.
  - Tratamiento: conjunto fijo de órdenes; órdenes desconocidas salen con código 64 (`EX_USAGE`);
    `init`, `api set`, `update apply`, `ledger snapshot create`, `ledger snapshot fetch`, `systemd
    unit` y `export` rechazan una opción desconocida o repetida; las acciones que abren APIs a la
    red o sustituyen datos piden `--yes`.
  - Pruebas: unitarias, integración.
- **socket de administración `radix/admin/1`.** La controla: procesos locales que puedan abrir
  el socket.
  - Tratamiento: socket solo del dueño, llamante identificado por el kernel, límites por cliente,
    toda acción auditada antes: [detalle](#socket-de-administración).
  - Pruebas: fuzz (`admin-core/src/fuzz_tests.rs`), unitarias, integración (`tests/actions.rs`).
- **MCP por stdio.** La controla: el agente de IA lanzado por el operador.
  - Tratamiento: líneas limitadas a 64 KiB y argumentos a 1 KiB; las herramientas de lectura
    devuelven solo conteos y resúmenes (sin direcciones de pares); las herramientas de acción solo
    *piden* al socket de administración (`config_set` solo se ofrece donde `radixd` puede escribir
    `radixd.toml`), de modo que el servicio aplica los mismos niveles y auditoría que para `node
    restart|stop|start`.
  - Pruebas: fuzz (`mcp/src/fuzz_tests.rs`), inspector oficial de MCP.
- **escucha de métricas (TCP).** La controla: procesos locales (loopback) y páginas web a través
  del navegador.
  - Tratamiento: solo loopback, límites por conexión, `Host` comprobado:
    [detalle](#escucha-de-métricas).
  - Pruebas: unitarias, pruebas de cliente lento y de tope de conexiones
    (`cli/src/metrics_server.rs`).
- **descargas HTTPS (`init`, `update`, `snapshot fetch`).** La controla: el servidor de
  *releases* o quien publique un snapshot.
  - Tratamiento: `curl` limitado a `--proto =https` (y `file:` para snapshots locales), TLS ≥ 1.2;
    las versiones del nodo se comprueban contra sumas sha256 compiladas en `radix-cli`; el JSON de
    *releases* y los manifiestos de snapshot se tratan como texto no confiable.
  - Pruebas: fuzz (`cli/src/parser_fuzz_tests.rs`).
- **archivo de snapshot.** La controla: quien lo haya publicado.
  - Tratamiento: sha256 verificado antes de usarlo; listado antes de descomprimir y rechazado si
    alguna entrada sale de `state_manager/` (rutas absolutas, `..`); descomprimido con
    `--no-same-owner`; nunca incluye pares, `safety_store`, claves ni ajustes; la base anterior se
    conserva y se restaura si el nodo no vuelve a funcionar correctamente.
  - Pruebas: fuzz, unitarias, prueba en VM.
- **contraseña del keystore.** La controla: el operador en cada arranque.
  - Tratamiento: nunca se guarda ni se anota; llega al nodo por el entorno o, con el fork, como
    ruta de fichero: [detalle](#contraseña-del-keystore).
  - Pruebas: unitarias, integración.
- **el propio servicio (`radix-cli systemd unit`, `init`).** La controla: un nodo o proceso
  `radixd` comprometido.
  - Tratamiento: usuario sin privilegios, sin capacidades, sistema de solo lectura:
    [detalle](#unidad-de-systemd).
  - Pruebas: unitarias (`systemd_cmd_tests.rs`, `RemoveIPC` en `init_cmd_tests.rs` e
    `init_shared_tests.rs`), probado en nodo de laboratorio.
- **ficheros que edita root y descargas que desempaqueta root (`api set`, `config set`,
  `update`, `snapshot fetch`).** La controla: un nodo comprometido, cuyo usuario puede escribir
  en la misma carpeta que esos ficheros.
  - Tratamiento: sin seguir enlaces de otro usuario; una *release*, siempre en una carpeta de
    root; un snapshot, también, o lo descarga y desempaqueta el usuario del nodo:
    [detalle](#ficheros-que-edita-root).
  - Pruebas: unitarias (`whole_file_tests.rs`, `safe_folder_tests.rs`, `init_cmd_tests.rs`,
    `doctor_env_tests.rs`, `node_user_tests.rs`).
- **`.config` y fichero de entorno del nodo.** La controla: el operador.
  - Tratamiento: leídos solo para rutas y puertos; `import` lee la unidad creada por
    `babylon-nodecli` sin ejecutarla.
  - Pruebas: unitarias.
- **ruta de *stream* de la Core API (N10a, fork).** La controla: clientes de la Core API
  (loopback por defecto).
  - Tratamiento: tamaño de página 1–1000 y tope de bytes; historial podado responde 410 con la
    primera versión almacenada.
  - Pruebas: pruebas del *handler* en el fork (`stream_ledger_transactions_tests.rs`: página
    1–1000, tope de bytes, 410 bajo el suelo de poda); páginas comparadas con el *stream* oficial
    en mainnet.
- **base de datos del ledger (fork).** La controla: el nodo.
  - Tratamiento: el *write-ahead log* se mantiene donde la compilación oficial lo reproduce, de
    modo que cualquiera de las dos compilaciones puede abrir la base de la otra sin perder
    escrituras; `radixd` también devuelve a su sitio, antes de cada arranque, después de cada
    parada y antes de un snapshot, los logs que una compilación anterior del fork dejó en
    `state_manager/wal`.
  - Pruebas: pruebas de interoperabilidad de RocksDB (fork), integración (`tests/wal_layout.rs`).

No expuesto en F1: sin escucha en interfaces públicas por defecto, sin MCP remoto, sin iroh. Las
acciones peligrosas (acortar historial, claves, binarios, HTTP público) solo se ofrecen a root en
la CLI local hasta que exista aprobación con billetera (prevista para F5).

### Socket de administración

- Creado con permisos `0600`: solo el usuario del nodo y root.
- El uid y el pid del llamante vienen del kernel (`SO_PEERCRED`), nunca de la petición.
- Cada cliente tiene una línea de como máximo 4 KiB y 200 ms en total para enviarla; se comprueba
  la forma exacta de la petición.
- El socket nunca espera por un cliente: conexiones no bloqueantes, cada pasada lee solo lo que ha
  llegado, siempre se responde una línea completa y se mantienen como máximo 64 conexiones sin
  terminar (se descarta primero la más antigua). Con 32 clientes goteando, `status` responde en
  1 ms y SIGTERM detiene `radixd` en 0,11 s (`tests/memory_budget.rs`,
  `bench/probes/admin_slow_clients.py`).
- Los ajustes son peligrosos salvo los de la lista permitida, y los peligrosos requieren root.
- Cada acción se añade a un registro de auditoría `0600` **antes** de ejecutarse y se rechaza si
  esa escritura falla. El registro rota a los 8 MiB conservando un archivo anterior, para que una
  inundación de peticiones rechazadas no llene el disco.

### Escucha de métricas

- Solo loopback: cualquier otra dirección de escucha se rechaza al validar la configuración.
- La cabecera de la petición está acotada a 8 KiB y tiene 2 s en total. Hasta F2 los 2 s eran por
  lectura, así que un cliente que mandaba un byte cada 1,5 s ocupaba el único hilo y una lectura de
  métricas esperó 42 s.
- Cada conexión tiene su hilo, como mucho 16 a la vez; las demás se cierran al instante.
- La misma comprobación de `Host` que la API (`[metrics] hosts`, ver
  [Páginas web](#páginas-web-en-el-navegador-del-operador)), así que una página con *DNS
  rebinding* no puede leerlas.
- Sirve solo contadores, nunca configuración ni secretos.

### Contraseña del keystore

- Se lee mediante `systemd-ask-password` o un fichero de credencial; nunca en `radixd.toml`, logs,
  métricas ni `status`; nunca como argumento de la línea de comandos.
- Por defecto llega al nodo oficial de la única forma que este lee, en su entorno
  (`RADIX_NODE_KEYSTORE_PASSWORD`), legible por el usuario del nodo y root en
  `/proc/<pid>/environ`.
- Con `[java] keystore_password_file = true` y el nodo del fork, solo se pasa la ruta del fichero
  de credencial (`RADIX_NODE_KEYSTORE_PASSWORD_FILE`), así que la contraseña no está en ningún
  entorno.
- El servicio desactiva los volcados de núcleo (`LimitCORE=0`) para que un fallo no la escriba en
  disco.

### Unidad de systemd

- Corre con el usuario del nodo. `init` crea uno propio; `import`, el modo de ledger compartido y
  un `--user` existente reutilizan uno. `RemoveIPC=true` borra todos los objetos IPC System V y
  POSIX del usuario en cada parada, así que solo se activa cuando el usuario es exclusivo del nodo:
  creado por `init`, o `systemd unit --exclusive-user`.
- Sin capacidades (`CapabilityBoundingSet=` vacío), `NoNewPrivileges`.
- `ProtectSystem=strict`, con `ReadWritePaths` solo al ledger, la carpeta de trabajo del nodo, el
  archivo de datos de clases, el registro de auditoría y la carpeta de `radixd.toml`.
- `/tmp` y dispositivos privados; kernel, reloj, nombre de máquina, logs y `/proc` de otros
  ocultos.
- Solo llamadas al sistema nativas de `@system-service`; familias de direcciones limitadas a unix,
  IPv4, IPv6 y netlink.
- `MemoryMax=90%`, sin volcados de núcleo.
- La puntuación de exposición de `systemd-analyze security` ([medida en F1 §4](../phases/F1.es.md#4-mediciones-antes-y-después))
  es la misma con o sin `RemoveIPC`.
  `MemoryDenyWriteExecute` y `ProcSubset=pid` se omiten porque la JVM los necesita.

### Ficheros que edita root

- `init` deja en manos de root la carpeta que contiene `node.config`, el fichero de entorno, las
  *releases* y los snapshots descargados. El nodo solo escribe dentro de ella en `ledger` y
  `work`, así que no puede poner otro fichero en el lugar de uno que root lee o ejecuta.
- Un fichero se sustituye mediante un temporal nuevo: lo que tuviera ese nombre se borra antes y
  nunca se abre (`O_EXCL`), y el dueño y los permisos se fijan sobre el fichero abierto. Su carpeta
  se abre nombre a nombre y se mantiene abierta (`safe_folder.rs`). Se rechaza un fichero que sea
  un enlace, y también un enlace en el camino que no creara root ni quien ejecuta la orden. El
  fichero debe conservar el texto del que partió el cambio, así que una carpeta cambiada mientras
  `update` descarga una *release* no desvía a otro fichero lo que root escribe, ni lo que leyó.
- Un `init` anterior a esta regla dejaba la carpeta al usuario del nodo. `doctor` avisa y da la
  orden que lo corrige: la carpeta pasa a ser de root, con el *sticky bit*. El usuario del nodo
  aún puede añadir nombres, así que root no crea ni descarga nada ahí: es la regla siguiente.
- Antes de que root descargue una *release* o un snapshot, o escriba los ficheros de un nodo,
  radix-cli mira la carpeta, todas las de encima y cada enlace del camino, por si el usuario del
  nodo puede cambiar alguno: es suyo, o su grupo o cualquiera puede escribir en él
  (`safe_folder.rs`). Root lo mira por sí mismo y no pregunta a ningún proceso de ese usuario, que
  podría contestar cualquier cosa; lo que no se puede mirar cuenta como abierto. Si hay alguno
  abierto, una *release* va a una carpeta de root junto a la de estado de radixd, un snapshot lo
  descarga y desempaqueta el propio usuario del nodo, e `init` no escribe ningún fichero del nodo hasta que se cierre
  la carpeta que indica. `init` rechaza además una carpeta con un enlace que no creó root. Si
  systemd no dice con qué usuario corre un servicio, la orden se detiene: no lo toma por root.
- babylon-nodecli deja toda su carpeta de /etc al usuario del nodo. `doctor` avisa de cada una de esas
  carpetas en un nodo importado.
- Un snapshot que descargó el usuario del nodo queda donde ese usuario puede cambiarlo. Su sha256
  protege entonces frente a una descarga dañada o alterada, no frente a ese usuario, que podría
  cambiar el archivo tras la comprobación; nada de él se escribe con los permisos de root. En una carpeta
  de descarga que un radix-cli anterior creó como root no se escribe: la orden dice cómo entregarla.

## Superficie añadida en F2

F2 añade el índice propio de `radixd` sobre el ledger y una API HTTP compatible con el Gateway
servida desde él.

- **API compatible con el Gateway (`[index] api_bind`).** La controla: procesos locales y
  páginas web a través del navegador.
  - Tratamiento: solo loopback, solo lectura, conexiones y temporizadores acotados:
    [detalle](#api-compatible-con-el-gateway).
  - Pruebas: rutas comparadas con el Gateway de mainnet (respuestas grabadas), fuzzing por
    mutación del lector de cuerpos (`api-compat/src/newtonsoft/fuzz_tests.rs`), pruebas de
    cabecera lenta, conexiones locales y cierre (`api-compat/src/serve_tests.rs`,
    `guard_tests.rs`).
- **páginas web en el navegador del operador.** La controla: cualquier sitio que visite.
  - Tratamiento: pueden enviar pero no leer; `Host` comprobado contra *DNS rebinding*:
    [detalle](#páginas-web-en-el-navegador-del-operador).
  - Pruebas: unitarias (`admin-core/src/host_tests.rs`), HTTP de punta a punta
    (`cli/src/index_service_tests.rs`), configuración (`index.api_hosts` rechazado si no son
    nombres de máquina).
- **páginas del *stream* N10a (seguimiento).** La controla: la Core API del nodo, o quien
  responda en su dirección.
  - Tratamiento: cada página se comprueba antes de usarla: empieza donde se pidió, sin huecos,
    bajo el tope anunciado, siguiente página exactamente cuando queda alguna, tope de tamaño; una
    página de una compilación anterior del nodo (hex) se nombra como tal; el SBOR se decodifica y
    sus hashes deben reconstruir las raíces del ledger que declara la página; las firmas de los
    validadores aún no se comprueban, así que del contenido se confía en quien responda en esa
    dirección; una página rechazada se avisa (una vez por hora mientras se repite) y no se guarda
    nada de ella.
  - Pruebas: unitarias (`ledger-source`), fuzzing de recibos (`ingest/src/fuzz_tests.rs`), páginas
    reales de mainnet.
- **base de datos del nodo, leída por la siembra.** La controla: el nodo.
  - Tratamiento: se abre como secundaria de RocksDB de solo lectura, con sus ficheros auxiliares
    en un directorio de `radixd` que se borra al acabar; la siembra corre en un proceso hijo
    (`radixd index-seed`) que muere con `radixd run` (señal por muerte del padre, y comprueba el
    pid de su padre antes de empezar), así que su memoria vuelve al sistema al terminar.
  - Pruebas: integración con el corpus de mainnet (`real-data-tests.sh`), pruebas del proceso
    hijo.
- **directorio del índice.** La controla: `radixd` (el usuario del servicio).
  - Tratamiento: solo datos públicos del ledger, ningún secreto; con la unidad de systemd está
    dentro de `StateDirectory` con modo 0700; una siembra cortada no deja cursor, y radixd borra
    sus filas antes de volver a sembrar; lo mismo hace el primer arranque de un radixd que guarda
    otras tablas.
  - Pruebas: unitarias (`index-store`), pruebas del servicio.
- ***write-ahead logs* del nodo (los mueve `radixd`).** La controla: `radixd`.
  - Tratamiento: no se mueve nada mientras otro proceso tenga el `LOCK` de la base (un nodo en
    marcha); `run` y `snapshot` lo dicen en su lugar.
  - Pruebas: unitarias con un proceso hijo que tiene el cerrojo, integración
    (`tests/wal_layout.rs`).

### API compatible con el Gateway

- Esta sección trata de la dirección local, `[index] api_bind`; la pública está en
  [F3](#superficie-añadida-en-f3). Solo loopback: cualquier otra dirección se rechaza al comprobar la configuración.
- Rutas sobre datos públicos del ledger. Solo `/transaction/submit` envía algo: una transacción ya
  firmada.
- Como mucho 1024 conexiones, 64 por dirección salvo las de esta máquina. Los clientes locales
  comparten una dirección de loopback, así que ahí un límite por dirección sería uno solo para
  todos.
- Con todas las conexiones ocupadas, una nueva se queda el sitio de la más antigua del cliente que más
  tiene, en la red (/24, o /48 en IPv6) que más tiene. Así, muchas direcciones de una red no dejan
  fuera a los demás, y una red con una sola conexión nunca la pierde. Solo la llenan tantas redes como
  conexiones hay. `radixd run` avisa al operador, como mucho una vez por minuto.
- Una conexión se cierra tras 30 s sin tráfico, y la cabecera de una petición debe llegar entera en
  30 s, como en Kestrel, el servidor del Gateway. Antes `axum::serve` no ponía temporizador, así
  que el límite de hyper estaba apagado y un cliente que mandaba un byte cada 2 s seguía conectado
  para siempre.
- Toda respuesta lleva `X-Content-Type-Options: nosniff`.
- Los cuerpos los lee una adaptación a Rust del lector JSON del Gateway de referencia, con un
  anidamiento máximo de 32.

### Páginas web en el navegador del operador

- Una página puede enviar un POST «simple» entre sitios (`text/plain`; el Gateway de referencia
  también lo acepta), pero en esta dirección `radixd` no envía cabeceras CORS, así que la página no puede leer la
  respuesta.
- *DNS rebinding*: una página en un nombre que apunta a 127.0.0.1 es del mismo origen y podría
  leer. Por eso solo se responde si `Host` es esta máquina (`localhost`, `*.localhost`, una
  dirección de loopback) o un nombre que el operador pone en `[index] api_hosts` (`[metrics] hosts`
  para las métricas; `"*"` desactiva la comprobación). Cualquier otro recibe 403 antes de llegar a
  ninguna ruta, también durante la siembra.
- Riesgo residual: una página aún puede enviar peticiones que gastan CPU, dentro de los límites de
  conexiones y de los hilos de lectura de la API (`[index] api_read_threads`, por defecto la mitad
  de los núcleos de la máquina), así que no puede quitarle la CPU al nodo.

## Superficie añadida en F3

F3 añade la dirección pública, las rutas que preguntan al nodo y las de las tablas nuevas del índice,
y un prototipo de la exportación del historial de F4, que se lanza a mano.

- **dirección pública de la API (`public_http`, `[public]`).** La controla: cualquiera que
  llegue a la máquina.
  - Tratamiento: cerrada por defecto; cada cliente (una dirección IPv4 o un /64 de IPv6) y su red
    tienen un presupuesto de tiempo de hilo medido, que se comprueba antes de leer el cuerpo; un
    cliente tiene 64 conexiones y, con todas ocupadas, cede la red que más tiene; tiene tres
    peticiones en marcha a la vez, contando las que dejó a medias, así que nunca ocupa las cuatro
    simulaciones; los hilos de lectura y las preguntas al nodo se reparten por igual entre los
    clientes que piden, así que una multitud de direcciones no pasa delante de los demás: las
    nunca vistas van una tras otra y quien ya estaba pasa entre ellas, y una página larga se
    prepara poco a poco, un trozo por turno; una petición que los espera demasiado recibe `503`;
    una respuesta cuenta hasta que se ha enviado, y la memoria de las de todos tiene un tope, así
    que leer despacio no llena la memoria; se guardan 65 536 presupuestos como máximo y después
    uno compartido; 60 s por petición como máximo; a `X-Forwarded-For` solo se le cree si viene de
    esta máquina o de los proxies que pone el operador; cualquier página web puede leer las
    respuestas, que son todas datos públicos del ledger; sin comprobar `Host`, porque no hay nada
    privado a lo que llegar; HTTPS con el certificado del operador (`public.certificate`), 30 s
    como máximo para acordar el cifrado, y ninguna respuesta sin cifrar mientras el certificado no
    sirva; sin certificado ni un proxy que ponga TLS, cualquiera en el camino puede leer y cambiar
    las respuestas, y `doctor` lo avisa.
  - Pruebas: presupuestos, proxies y CORS (`api-compat/src/public_tests.rs`,
    `public/budget_tests.rs`, `public/address_tests.rs`), orden y espera máxima de los turnos
    (`api-compat/src/cost_tests.rs`, `turns_tests.rs`), once clases de abuso contra un nodo de
    mainnet (`scripts/qa/abuse.py`), las dos escuchas con conexiones reales, con `curl` para HTTPS
    (`cli/src/index_public_tests.rs`), certificados renovados, cortados y con otra clave
    (`api-compat/src/tls_tests.rs`).
- **simulaciones de transacciones (`/transaction/preview`, `/transaction/preview-v2`).** La
  controla: procesos locales y páginas web a través del navegador.
  - Tratamiento: cuerpo limitado a 4 MiB y comprobado antes de preguntar al nodo; cuatro a la vez
    como máximo, y tres de las de más de 8 KiB de petición, también si el cliente se va, para que
    no acaparen la CPU del nodo; 10 s y 64 MiB como máximo por respuesta; no se firma ni se envía
    nada a la red.
  - Pruebas: rechazos grabados del Gateway de mainnet y un nodo simulado
    (`api-compat/src/http/tests/previews.rs`), cliente (`cli/src/index_node_tests.rs`).
- **envío de transacciones (`/transaction/submit`).** La controla: procesos locales y páginas
  web a través del navegador.
  - Tratamiento: cuerpo limitado a 4 MiB; firmas, red y épocas comprobadas antes de preguntar al
    nodo; cuatro a la vez como máximo, 4 s cada una, en hilos que no usan las lecturas del índice;
    cinco intentos como máximo en cinco minutos cada vez que se envía; se recuerdan 10 000
    transacciones y se guardan 64 MiB de ellas, y como máximo 64 MiB de lo que el nodo dijo de
    ellas, y se sueltan antes las más antiguas; `radixd` no firma nada, así que solo se puede
    enviar lo que firmó su dueño.
  - Pruebas: rechazos grabados de los Gateways de mainnet y Stokenet y un nodo simulado
    (`api-compat/src/http/tests/submit.rs`), intentos y límites
    (`api-compat/src/submissions_tests.rs`).
- **estado de una transacción (`/transaction/status`).** La controla: procesos locales y páginas
  web a través del navegador.
  - Tratamiento: el hash se comprueba y descodifica antes de preguntar al nodo; dieciséis
    preguntas a la vez como máximo, 5 s cada una, en hilos que no usan las lecturas del índice; si
    el nodo no responde, un error y nunca «desconocida».
  - Pruebas: respuestas grabadas del Gateway y de un nodo de mainnet, y un nodo simulado
    (`api-compat/src/http/tests/status.rs`), todos los estados
    (`api-compat/src/tx_status_tests.rs`).
- **detalle de una transacción (`/transaction/committed-details`).** La controla: procesos
  locales y páginas web a través del navegador.
  - Tratamiento: el hash se comprueba y descodifica antes de preguntar al nodo; al nodo solo se le
    pide lo que la petición solicita; ocho preguntas a la vez como máximo, 10 s cada una, en hilos
    que no usan las lecturas del índice, y como máximo cuatro más para encontrar la ronda de una
    transacción antigua; una respuesta del nodo que no se entiende es un error, nunca una
    transacción a medias.
  - Pruebas: transacciones reales tal como las dieron el nodo y el Gateway de mainnet, y un nodo
    que responde mal (`api-compat/src/http/tests/committed_details.rs`), transacciones de todas
    las clases de manifiesto (`manifest/src/classes_tests.rs`).
- **estado de un subintent (`/transaction/subintent-status`).** La controla: procesos locales y
  páginas web a través del navegador.
  - Tratamiento: el hash se comprueba y descodifica antes de leer el índice; una sola búsqueda por
    clave, y al nodo no se le pregunta; una fila que no se entiende es un error y nunca
    «desconocido».
  - Pruebas: respuestas grabadas de los Gateways de Stokenet y mainnet
    (`api-compat/src/http/tests/subintent_status.rs`), transacciones reales que se confirman, que
    fallan y que comparten un subintent (`indexer/src/subintents_tests.rs`).
- **prevalidación de un depósito (`/transaction/account-deposit-pre-validation`).** La controla:
  procesos locales y páginas web a través del navegador.
  - Tratamiento: 20 recursos como máximo, y cada dirección se comprueba antes de leer el índice;
    unas pocas búsquedas por clave para cada uno, y al nodo no se le pregunta; una fila que no se
    entiende es un error y nunca «permitido».
  - Pruebas: respuestas grabadas del Gateway de mainnet, con peticiones raras incluidas
    (`api-compat/src/http/tests/deposit_check.rs`).
- **flujo de transacciones (`/stream/transactions`).** La controla: procesos locales y páginas
  web a través del navegador.
  - Tratamiento: los filtros, las direcciones, el cursor y el límite se comprueban antes de leer
    el índice; 100 transacciones por página como máximo, y una página acaba al haber leído un
    número fijo de filas del índice, sean cuales sean sus filtros, y también cuando su respuesta
    ocupa 32 MiB o ha leído 96 MiB del nodo, siempre con una transacción al menos; como máximo
    ocho respuestas del nodo esperan a la vez a ser contadas, entre todas las peticiones, y solo
    como texto; al nodo solo se le piden las versiones encontradas y lo que la petición solicita,
    con los límites del detalle de una transacción (ocho preguntas a la vez como máximo,
    compartidas con él); se guardan hasta 48 MiB de las transacciones más nuevas, con los inicios
    de ronda, uno por segundo, aparte de las demás, para que quien los lea no obligue a pedir otra
    vez al nodo las de los usuarios; una respuesta del nodo a la que le falta una transacción o
    que no se entiende es un error, nunca una página con un hueco; una página a la que le pueden
    faltar transacciones antiguas lo dice en una cabecera.
  - Pruebas: transacciones reales tal como las dieron el nodo y el Gateway de mainnet, páginas,
    cursores, límites y filtros (`api-compat/src/http/tests/tx_stream.rs`), lo que se le pide al
    nodo (`api-compat/src/http/tests/tx_stream/asked_of_the_node.rs`), y páginas de transacciones
    muy grandes y muchas a la vez (`api-compat/src/http/tests/tx_stream/bounded.rs`).
- **lista de validadores (`/state/validators/list`).** La controla: procesos locales y páginas
  web a través del navegador.
  - Tratamiento: 1000 validadores por página como máximo, cada uno leído por clave y con una
    página de sus metadatos; al nodo no se le pregunta; lo que el índice no tiene es un error,
    nunca se inventa.
  - Pruebas: validadores inventados: orden, páginas, conjunto activo y cambios de comisión
    (`api-compat/src/validators_tests.rs`).
- **esquemas de una entidad (`/state/entity/page/schemas`).** La controla: procesos locales y
  páginas web a través del navegador.
  - Tratamiento: la dirección, el cursor y el límite se comprueban antes de leer el índice; 20
    esquemas por página como máximo, cada uno leído por clave, tras recorrer la lista de hashes de
    esa misma entidad; al nodo no se le pregunta; un esquema de la lista que el índice no tiene, o
    una fila que no se entiende, es un error.
  - Pruebas: respuestas grabadas del Gateway de mainnet, con peticiones raras incluidas
    (`api-compat/src/http/packages/tests.rs`), y paquetes reales con varios esquemas en versiones
    anteriores (`api-compat/src/entity_schemas_tests.rs`).
- **disponibilidad de los validadores (`/statistics/validators/uptime`).** La controla: procesos
  locales y páginas web a través del navegador.
  - Tratamiento: 200 direcciones como máximo, y cada una se comprueba antes de leer el índice;
    para cada una, tres filas de sus épocas como máximo, sean cuales sean las épocas pedidas; al
    nodo solo se le pregunta para situar un `from_ledger_state` anterior a las rondas del índice,
    por bisección, con los límites del detalle de una transacción (ocho preguntas a la vez como
    máximo, compartidas con él); una suma a la que le faltan épocas se rechaza, nunca se da en
    parte.
  - Pruebas: respuestas grabadas del Gateway de mainnet, con peticiones raras e inicios antiguos
    (`api-compat/src/http/tests/uptime.rs`), y épocas al azar comparadas con la propia consulta
    del Gateway (`api-compat/src/uptime_tests.rs`).
- **entidades por requisito de rol (`/extensions/entities-by-role-requirement/page` y
  `/lookup`).** La controla: procesos locales y páginas web a través del navegador.
  - Tratamiento: 50 requisitos como máximo, y cada dirección se comprueba antes de leer el índice;
    100 entidades por página como máximo, y 20 por cada requisito de `/lookup`, leídas en orden
    desde donde diga el cursor, y el total, de una sola fila; un cursor que no se entiende empieza
    desde el principio, como en el Gateway; al nodo no se le pregunta; un índice al que le pueden
    faltar reglas se niega, nunca da una parte; una fila que no se entiende es un error.
  - Pruebas: respuestas grabadas del Gateway de mainnet, con peticiones raras incluidas
    (`api-compat/src/http/tests/role_requirements.rs`), y la génesis de mainnet indexada y
    comparada con lo que lista el Gateway (`api-compat/src/http/packages/tests/asked_badges.rs`).
- **titulares de un recurso (`/extensions/resource-holders/page`).** La controla: procesos
  locales y páginas web a través del navegador.
  - Tratamiento: un recurso por petición, y su dirección se comprueba antes de leer el índice;
    1000 titulares por página como máximo, leídos en orden desde donde diga el cursor, y el total,
    de una sola fila; un cursor cuya cantidad no es un número se rechaza con un 400, y cualquier
    otro que no se entienda empieza desde el principio, como en el Gateway; al nodo no se le
    pregunta; un índice al que le pueden faltar titulares se niega, nunca da una parte; una fila
    que no se entiende es un error.
  - Pruebas: respuestas grabadas del Gateway de mainnet, con peticiones raras incluidas
    (`api-compat/src/http/tests/resource_holders.rs`), y la génesis de mainnet indexada y
    comparada con los saldos que da el Gateway (`api-compat/src/http/packages/tests/held.rs`).
- **a qué corresponde una insignia implícita (`/extensions/implicit-requirements/lookup`).** La
  controla: procesos locales y páginas web a través del navegador.
  - Tratamiento: 100 requisitos como máximo, cada dirección se comprueba antes de leer el índice y
    solo se admiten los cinco recursos del motor; una fila por requisito como máximo, leída por su
    clave exacta; un id que no es un hash no corresponde a nada, como en el Gateway; al nodo no se
    le pregunta; un índice al que le pueden faltar insignias se niega, nunca da una parte; una
    fila que no se entiende, o que no encaja con su recurso, es un error.
  - Pruebas: respuestas grabadas del Gateway de mainnet, con peticiones raras incluidas
    (`api-compat/src/http/tests/implicit_requirements.rs`), la génesis de mainnet indexada y
    comparada con los *blueprints* que resuelve el Gateway (`indexer/src/implicit_tests.rs`), y
    los firmantes de transacciones reales comparados con el propio validador del motor
    (`ledger-types/src/signers_tests.rs`).
- **`export run|verify` (prototipo): páginas N10a de `--core-api`.** La controla: quien responda
  en esa URL.
  - Tratamiento: cuerpo limitado a 2 GiB, 120 s por petición; cada página pasa las comprobaciones
    de `ledger-source` (empieza donde se pidió, sin huecos, bajo el tope anunciado, siguiente
    página exactamente cuando queda alguna, base64), pero aún no se decodifica ni se comprueba con
    las pruebas firmadas (F4); una página rechazada detiene la ejecución y no se escribe nada de
    ella.
  - Pruebas: mutación de páginas y unitarias (`ledger-source`), fuzz de manifiestos y segmentos
    (`history-export/src/fuzz_tests.rs`), unitarias.
- **`export run|verify`: `manifest.json` y segmentos en `--out`.** La controla: quien pueda
  escribir en ese directorio (el operador).
  - Tratamiento: manifiesto analizado con `serde_json`, versiones imposibles rechazadas, segmentos
    añadidos solo en orden; `verify` lee un segmento solo cuando su tamaño y su SHA-256 coinciden
    con el manifiesto, porque el lector parquet entra en pánico con algunos ficheros dañados
    (parquet 60.2), así que un directorio hostil queda fuera del alcance hasta F4.
  - Pruebas: fuzz (manifiestos mutados; segmentos mutados avisados como cambiados), unitarias.

## Fuzzing

Los analizadores controlados por un atacante se someten a pruebas deterministas de mutación en
cada ejecución de las pruebas, con la toolchain estable fijada. Las entradas válidas se mutan byte a byte: estructura
JSON insertada, pasos de ruta, números extremos, no ASCII. Cada analizador recibe 20 000 casos por
defecto. Cada caso comprueba que nada entra en pánico y que todo lo aceptado cumple sus invariantes.
`RADIXD_FUZZ_CASES` sube el número de casos.

Comparten un único generador con semilla fija
(`radixd_testdata::fuzz`), así que una entrada que falla vuelve a salir en la siguiente ejecución. Cubierto en F1: `radixd.toml` y sus sobrescrituras, el manejador
JSON-RPC de MCP, la línea de petición del socket de administración, el manifiesto y listado de
archivos de snapshot, la punta de la Core API y el JSON de *releases*. F2 añade las páginas N10a
(`ledger-source`), los recibos y los *substates* y eventos que contienen (`ingest`) y los cuerpos de
petición de la API compatible con el Gateway (`api-compat`, 1 000 000 de casos comprobados en 33 s).
F3 añade el manifiesto y los segmentos de `export` (`history-export`); sus páginas pasan por
`ledger-source`. F3 cubre además todas las rutas de esa API, de la petición a la respuesta
(`api-compat/src/http/tests/fuzz.rs`): a una petición buena de cada una se le cambian valores y
bytes, sobre un índice con la génesis de mainnet, y ninguna respuesta puede ser un 500 ni tardar
más de 5 s. También se cambian los bytes de las transacciones que se envían, a partir de
transacciones reales de las dos versiones (`api-compat/src/http/tests/fuzz/transactions.rs`). Se
comprobaron 300 000 casos de cada una en menos de 4 minutos.

`cargo-fuzz` guiado por cobertura (libFuzzer) necesita una toolchain nightly y no es hermético, así
que se ejecuta aparte. Complementa las pruebas de mutación en los
analizadores de entradas binarias más grandes, donde la mutación determinista cubre menos del
espacio de entrada. `fuzz/` tiene tres objetivos de libFuzzer, que corren cada mes en CI
y a mano con `scripts/qa/fuzz.sh`:

- `receipt`: el SBOR de un recibo o de sus identificadores, y luego cada dato que `ingest` saca de
  él y cada decodificador de bytes sobre cada *substate* que escribe.
- `substate`: los bytes de un *substate* directamente a esos decodificadores.
- `page`: una página de `/stream/ledger-transactions`.

Cada corpus empieza con las páginas reales de mainnet de
`testdata/mainnet` (18 páginas, 7329 transacciones: 21 987 recibos, identificadores y
transacciones). Primera pasada (2026-12-17, 60 s cada uno): 270 000 recibos, 4 millones de
*substates* y 2900 páginas, sin hallazgos; un `panic!` puesto a propósito en `fungible_vault_amount`
se encontró antes del minuto. `ingest` también corre bajo Miri (`scripts/qa/miri.sh`, sin
comportamiento indefinido en sus pruebas que no leen el corpus zstd) y su aritmética de saldos bajo
Kani.

## Reglas vigentes desde ahora

- Nunca secretos en `radixd.toml`, logs, métricas ni `status`.
- Las operaciones del nodo y toda acción del servidor MCP las decide el servicio y quedan
  auditadas antes de ejecutarse; las órdenes que editan ficheros actúan con los permisos del
  usuario que las ejecuta; `systemd start|stop|restart` (root) y `update apply` reinician con
  systemctl, fuera del registro de auditoría.
