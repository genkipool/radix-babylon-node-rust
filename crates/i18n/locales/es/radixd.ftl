# Text a person reads, in Spanish. Every message here exists in every other catalog too.
version = { $name } { $version }
usage =
    Uso: { $name } <orden>
      version                 muestra la versión
      config check <fichero>  comprueba radixd.toml sin aplicarlo
      config get <clave> [fichero]           muestra un ajuste y de dónde sale
      config set <clave> <valor> [fichero]   cambia un ajuste (se comprueba antes)
      run [fichero]           ejecuta el nodo (servicio)
      init --network=stokenet|mainnet --dist=DIR|--version=VERSIÓN [--type=full|validator] [--indexes=on|off] [--dir=DIR] [--host-ip=IP] [--user=NOMBRE] [--tpm2|--ask-password]
                              un nodo nuevo desde cero (como root): usuario, ficheros, credencial y unidad
      systemd start|stop|restart [--type=full|validator]  el servicio radixd; start espera a que el nodo responda
      systemd unit [--user=NOMBRE] [--exclusive-user] [fichero]  muestra la unidad systemd endurecida para radixd
      import [--unit=FICHERO] imprime un radixd.toml para un nodo que babylon-nodecli lleva con systemd
      key info [fichero]      la clave pública y la dirección del nodo, para registrarlo como validador
      doctor [--json] [fichero] revisa la instalación y la máquina, dice qué arreglar (no cambia nada)
      doctor --report <salida> [fichero]  escribe un fichero de diagnóstico para pedir ayuda, sin secretos, IPs ni identificadores
      status [--json] [fichero]  estado del nodo en marcha (sale 0 sano, 1 aviso, 2 crítico)
      node restart|stop|start [fichero]  reinicia el nodo Java, lo para y lo deja parado, o lo vuelve a arrancar (radixd sigue en marcha; queda en el registro de auditoría)
      storage status [--json] [fichero]  espacio libre del ledger y cómo va la poda del historial
      api [fichero]           dónde escucha cada API y si la red puede llegar a ella
      api set <api> <IP[:puerto]> [--yes] [fichero]  cambia una API (core, system, prometheus, engine_state, metrics); abrirla a la red pide --yes
      update check [fichero]  la versión del nodo frente a la última versión oficial
      update apply <versión> [--yes] [fichero]  instala una versión junto a la actual y cambia a ella; vuelve a la anterior si el nodo no arranca sano
      ledger snapshot create <carpeta> --yes [fichero]  empaqueta la base del nodo con un manifiesto (para el nodo mientras empaqueta)
      ledger snapshot verify <manifiesto>  comprueba un archivo con su manifiesto y que solo lleva la base
      ledger snapshot fetch --from=URL [--sha256=HEX] [--yes] [fichero]  descarga y comprueba un snapshot; con --yes, lo pone en lugar de la base
      export run --core-api=URL --network=NOMBRE --out=DIR [--max-segments=N] [--retries=N]  escribe la historia del ledger en segmentos Parquet con un manifiesto (sigue donde se paró)
      export verify --out=DIR [--core-api=URL --network=NOMBRE [--allow-pruning=FICHERO]] [--sample=N]  comprueba los segmentos con el manifiesto, y con el nodo si se pide
      mcp [fichero]           servidor MCP para agentes por stdin/stdout (estado, doctor, ajustes y acciones del nodo auditadas)
unknown-command = Orden desconocida: { $command }. Ejecuta «{ $name } help» para ver la lista.
arg-not-text = Un argumento no es texto válido (UTF-8). No se ha hecho nada.
env-not-text = La variable de entorno { $name } no es texto válido (UTF-8). Corrígela o quítala.
read-not-found = No se pudo leer { $path }: el fichero no existe.
read-permission-denied = No se pudo leer { $path }: permiso denegado.
read-not-text = No se pudo leer { $path }: no es texto UTF-8.
read-other = No se pudo leer { $path }.
config-error-syntax = { $path } no es TOML válido en la línea { $line }, columna { $column }. No se ha cambiado nada; corrige el fichero y vuelve a comprobarlo.
config-error-unknown-key = { $path } tiene una clave que esta versión no conoce: { $key }. No se ha cambiado nada; revisa cómo está escrita.
config-error-missing-key = { $path } no fija { $key }, que no tiene valor por defecto. No se ha cambiado nada; añádela al fichero.
config-error-bad-value = El valor de { $key } ({ $origin }) no es válido. No se ha cambiado nada; los valores aceptados están en docs/guides/configuration.es.md.
config-error-bad-value-unlocated = { $path } tiene un valor que no es válido. No se ha cambiado nada.
config-error-unknown-override = La variable de entorno { $name } no corresponde a ningún ajuste. No se ha cambiado nada; corrígela o quítala.
config-error-override-hits-value = La variable de entorno { $name } entra en un ajuste que el fichero tiene como un valor simple. No se ha cambiado nada.
config-error-schema = { $path } usa la versión { $found } de los ajustes, pero este programa lee la versión { $supported }. No se ha cambiado nada; actualiza el programa.
config-ok = { $path } es válido.
config-origin-file = fichero
config-origin-env = variable de entorno
config-origin-default = valor por defecto
config-warnings = { $count ->
    [one] Hay una combinación que conviene revisar (el nodo arrancará igualmente):
   *[other] Hay { $count } combinaciones que conviene revisar (el nodo arrancará igualmente):
}
warning-validator-index = Validador con índices: más disco y memoria en la máquina que no debe perder propuestas. Las consultas las atienden los nodos completos.
warning-validator-serves-public = Validador sirviendo a otros: lecturas, vista previa y sincronización compiten con el consenso. Sírvelo desde un nodo completo.
warning-validator-public-http = Validador con public_http activado: abre un puerto en la máquina que no debe perder propuestas.
warning-validator-archive = Validador con la opción Archivo: el historial completo va en un nodo completo.
warning-validator-relay = Validador con relé: el tráfico del relé compite con el consenso.
warning-validator-snapshots = Validador haciendo snapshots: trabajo de disco y red que compite con el consenso.
warning-serve-without-index = Sirviendo a otros sin índices: solo se ofrecen vista previa, protocolo ligero, suscripciones y sincronización.
warning-http-without-index = public_http activado sin índices: las rutas compatibles con el Gateway no tendrían qué leer.
warning-http-in-clear = public_http sin certificado: cualquiera que esté en el camino puede leer y cambiar lo que responde la API. Pon [public] certificate y private_key, o la dirección de tu proxy inverso en trusted_proxies.
warning-destinations-unused = Hay destinos de subida, pero la opción Archivo está desactivada, así que no se sube nada.
warning-archive-without-destination = Opción Archivo activada sin destino: el historial se queda solo en esta máquina.
run-no-dist-dir = { $path } no dice dónde está el nodo Java: fija [java] dist_dir.
run-no-config-file = { $path } no dice qué configuración del nodo usar: fija [java] config_file.
run-env-file-line = La línea { $line } del fichero de entorno indicado en { $path } no es NOMBRE=valor.
run-cannot-start = No se pudo arrancar el nodo Java ({ $program }): { $reason }. Se vuelve a intentar solo; el mismo motivo se repite aquí como mucho una vez por hora.
run-reason-missing = no existe él o su carpeta de trabajo
run-reason-permission = el usuario del servicio no puede ejecutarlo o abrir su carpeta de trabajo (revisa dueño y permisos del programa y de las carpetas que lo contienen, y que su disco no esté montado con noexec)
run-reason-other = el sistema se negó a ejecutarlo ({ $detail })
run-wal-moved = Se movieron { $count } ficheros del registro de escritura de state_manager/wal a state_manager, donde todas las versiones del nodo los reproducen.
run-wal-in-use = No se arrancó el nodo Java: otro proceso tiene abierta la base del nodo en { $path }/state_manager (su LOCK está tomado). ¿Usa otro nodo o radixd el mismo .config? Páralo o pon otro db.location. Se vuelve a intentar solo; el mismo motivo se repite aquí como mucho una vez por hora.
run-wal-conflict = No se arrancó el nodo Java: un fichero del registro de escritura está a la vez en { $path }/state_manager/wal y en { $path }/state_manager, y solo tú puedes saber cuál es el actual. Aparta el antiguo. Se vuelve a intentar solo; el mismo motivo se repite aquí como mucho una vez por hora.
run-wal-unread = No se arrancó el nodo Java: no se pudieron mirar o mover los ficheros del registro de escritura de { $path }/state_manager ({ $reason }). Se vuelve a intentar solo; el mismo motivo se repite aquí como mucho una vez por hora.
run-wal-left = El nodo Java está parado, pero su registro de escritura no se pudo devolver a { $path }/state_manager ({ $reason }). No abras esta base con otra versión del nodo hasta que radixd lo haya arrancado de nuevo: se perderían las últimas escrituras.
run-wal-left-in-use = otro proceso tiene abierta la base
run-wal-left-both = un fichero está en las dos carpetas, state_manager y state_manager/wal, y solo tú puedes saber cuál es el actual
run-started = Nodo Java arrancado (proceso { $pid }).
run-exited = El nodo Java no está en marcha. Se reinicia en { $seconds } s (reinicio { $restarts }).
run-version = Arranca radixd { $version }.
run-stopped = radixd se ha parado.
run-ended = El nodo Java se ha parado, como le dijo radixd ({ $how }).
run-ended-alone = El nodo Java ha terminado sin que radixd se lo dijera ({ $how }).
run-end-code = código de salida { $number }
run-end-signal = señal { $number }
run-end-killed = lo cerró la señal { $number }, y no fue radixd: si nadie lo hizo, lo más probable es que el sistema se quedara sin memoria (compruébalo con «journalctl -k»)
run-hung = El nodo Java funcionaba y lleva { $minutes } min sin decir cómo está: se para y se arranca de nuevo.
run-stopping = Parando el nodo Java.
run-admin-action = Hecho, a petición del usuario { $uid } por el socket de administración: { $method }.
run-admin-accepted = El usuario { $uid } pidió { $method } por el socket de administración; radixd lo ha aceptado.
run-admin-nothing = El usuario { $uid } pidió { $method } por el socket de administración; no había nada que hacer (nodo: { $phase }).
run-admin-refused = El usuario { $uid } pidió { $method } por el socket de administración y no se hizo. { $reason }
run-no-audit = No se pudo escribir el registro de auditoría { $path } ({ $reason }), así que no se hizo la acción pedida por el socket de administración.
run-killed = El nodo Java no se paró en { $seconds } s ([java] stop_grace_seconds), así que radixd lo cerró a la fuerza.
run-health-starting = El nodo Java todavía no contesta a la comprobación de salud en { $url } ({ $reason }); es normal mientras arranca.
run-health-up = El nodo Java contesta y está al día con la red.
run-health-syncing = El nodo Java contesta y se está poniendo al día con la red.
run-health-out-of-sync = El nodo Java contesta, pero va por detrás de la red.
run-health-pre-genesis = El nodo Java contesta, pero todavía está antes de la génesis.
run-health-unknown = El nodo Java contestó a la comprobación de salud algo que este radixd no conoce.
run-health-refused = Algo contesta a la comprobación de salud en { $url }, pero con el estado HTTP { $status }, así que no se sabe cómo está el nodo. Revisa [java] health_url.
run-health-silent = El nodo Java lleva { $minutes } min en marcha y todavía no ha dicho cómo está en { $url } ({ $reason }). radixd lo deja en marcha y sigue preguntando.
run-health-unreachable = El nodo Java ha dejado de contestar a la comprobación de salud en { $url } ({ $reason }).
run-no-signals = El sistema no deja a radixd escuchar las señales de parada ({ $reason }), así que no arranca.
write-permission-denied = No se pudo escribir { $path }: permiso denegado. No se ha cambiado nada.
write-redirected = { $path } no es un fichero, o en su ruta hay un enlace que no creasteis ni root ni tú: seguirlo podría cambiar otro fichero. No se ha cambiado nada.
write-changed = { $path } cambió mientras la orden trabajaba: ya no es el fichero que se leyó. No se ha cambiado nada en él. Míralo y repite la orden.
write-other = No se pudo escribir { $path }. No se ha cambiado nada.
create-exists = { $path } ya existe: elige otro nombre. No se ha cambiado nada.
config-set-done = { $path }: { $key } cambiado. El fichero anterior se guarda como { $path }.bak.
config-set-hidden = Ojo: la variable de entorno { $name } tapa { $key }, así que el valor en uso no cambia hasta que la quites.
ask-not-running = radixd no está en marcha (nadie responde en { $socket }).
ask-permission-denied = Sin permiso para hablar con radixd en { $socket }: ejecútalo como el usuario del nodo o con sudo.
ask-no-answer = radixd no respondió a tiempo en { $socket }.
ask-refused = radixd rechazó la petición ({ $code }).
status-phase-waiting = radixd { $version }: el nodo Java está parado y se volverá a arrancar en breve.
status-phase-booting = radixd { $version }: el nodo Java está arrancando.
status-phase-running = radixd { $version }: el nodo Java está en marcha.
status-phase-stopping = radixd { $version }: el nodo Java se está parando.
status-phase-stopped = radixd { $version }: parado.
status-phase-held = radixd { $version }: el operador paró el nodo Java y sigue parado hasta "node start".
node-done-restart = El nodo Java se está reiniciando (ahora { $phase }).
node-done-stop = El nodo Java se está parando y seguirá parado (ahora { $phase }). Vuelve a arrancarlo con "node start".
node-done-start = El nodo Java está arrancando (ahora { $phase }).
mcp-node-unreachable = El nodo no respondió en { $url }, o respondió algo inesperado: ¿está en marcha? (radix-cli status)
admin-refused-not-root = Rechazado: este ajuste solo lo puede cambiar root en esta máquina (con sudo o editando el fichero).
admin-refused-no-audit = Rechazado: radixd no pudo escribir su registro de auditoría, así que no actúa. Revisa [admin] audit_log y su carpeta.
admin-refused-config-refused = Rechazado: el ajuste o su valor no es válido. No se ha cambiado nada.
admin-refused-config-read = Rechazado: radixd no pudo leer su fichero de configuración ({ $reason }). No se ha cambiado nada.
admin-refused-config-syntax = Rechazado: el propio fichero de configuración no es TOML válido (línea y columna { $reason }), así que no se puede cambiar ningún ajuste en él. No se ha cambiado nada.
admin-refused-config-write = Rechazado: no se pudo escribir el fichero de configuración ({ $reason }). No se ha cambiado nada. Si el fichero es de root, cámbialo con "radix-cli config set" como root.
admin-reason-changed = cambió mientras radixd trabajaba
admin-reason-link = no es un fichero, o en el camino hay un enlace que hizo otro usuario
admin-refused-config-hidden = Rechazado: una variable de entorno del servicio fija este ajuste, así que cambiar el fichero no haría nada.
admin-refused-bad-request = radixd no entendió la petición; ¿radix-cli y radixd son la misma versión?
admin-refused-too-long = Rechazado: la petición es demasiado larga.
status-health-up = Salud: al día.
status-health-syncing = Salud: poniéndose al día con la red.
status-health-out_of_sync = Salud: por detrás de la red.
status-health-booting_pre_genesis = Salud: antes de la génesis.
status-health-unknown = Salud: respondió con un estado que esta versión no conoce.
status-health-unreachable = Salud: no responde.
status-pid = Proceso: { $pid }
status-restarts = Reinicios: { $restarts } en { $minutes } min
run-no-socket = No se pudo abrir el socket de administración { $socket } ({ $reason }); no se arranca.
run-socket-taken = Ya hay otro radixd en marcha que contesta en el socket de administración { $socket }, así que este no arranca. Usa aquel, o pon a cada uno su [admin] socket.
run-metrics = Métricas en http://{ $bind }/metrics (radixd y el nodo Java).
run-no-metrics = No se sirven las métricas: no se pudo escuchar en { $bind } ({ $reason }). El nodo sigue como siempre.
run-index = Índice { $dir } abierto en la versión { $version } (0 es un índice vacío); su nodo está en { $core }. API compatible con el Gateway en http://{ $bind }.
run-public = La API está abierta a otras máquinas en { $scheme }://{ $bind }; cada cliente tiene { $work } ms de hilo de lectura por segundo ([public] client_work_ms).
run-public-no-limits = La API está abierta a otras máquinas en { $scheme }://{ $bind } sin límites por cliente ([public] limits = false): cualquiera puede ocupar todos los hilos con los que lee la API.
run-no-public = No se pudo abrir la API a otras máquinas en { $bind }: { $reason }. A los programas de esta máquina se les responde como siempre. radixd lo vuelve a intentar dentro de { $minutes } min; si esa dirección debe seguir siendo de otro programa, cambia [public] bind y arranca radixd de nuevo.
run-public-new-certificate = La API para otras máquinas usa el certificado nuevo desde ahora.
run-public-certificate-restored = Los ficheros del certificado de la API para otras máquinas vuelven a servir; el certificado en uso no ha cambiado.
run-public-certificate-kept = Los ficheros del certificado de la API para otras máquinas no sirven ahora: { $reason }. Se sigue usando el certificado ya cargado; los ficheros se vuelven a leer cada minuto.
run-public-no-certificate = La API no responde a otras máquinas porque su certificado no sirve: { $reason }. Los ficheros se vuelven a leer cada minuto, así que empezará a responder en cuanto estén bien; a los programas de esta máquina se les responde como siempre.
run-tls-read = no se pudo leer { $path } ({ $reason })
run-tls-no-certificate = { $path } no contiene ningún certificado PEM, o alguno está cortado o dañado
run-tls-no-key = { $path } no contiene ninguna clave privada PEM sin contraseña
run-tls-unusable = el certificado y la clave privada no funcionan juntos ({ $reason })
certificate-good = El certificado de la API para otras máquinas vale { $days } días más.
certificate-ending = El certificado de la API para otras máquinas acaba en { $days } días y nadie lo ha renovado: revisa lo que lo renueva (con certbot, «certbot renew --dry-run»). El nuevo se usa sin reiniciar.
certificate-over = El certificado de la API para otras máquinas ha caducado: las billeteras y las páginas web lo rechazan. Renuévalo; el nuevo se usa sin reiniciar.
certificate-early = El certificado de la API para otras máquinas todavía no vale: las billeteras y las páginas web lo rechazan. ¿Está bien el reloj de esta máquina?
doctor-certificate = El certificado de la API para otras máquinas no sirve: { $reason }. No se responde a ninguna otra máquina, salvo que radixd run ya tuviera uno bueno.
run-no-index-store = No se pudo abrir el índice { $dir }: { $reason }. El nodo sigue mientras tanto sin su índice ni su API; radixd lo vuelve a intentar dentro de { $minutes } min.
run-no-index-api = No se pudo abrir la API en { $bind }: { $reason }. El nodo sigue mientras tanto sin su índice ni su API; radixd lo vuelve a intentar dentro de { $minutes } min.
run-no-index-node-config = No se pudo leer la configuración del nodo { $path }: { $reason }. Sin ella el índice no sabe cuál es su nodo, que sigue mientras tanto sin su índice ni su API; radixd lo vuelve a intentar dentro de { $minutes } min.
run-api-stopped = La API no contesta: el sistema no dio a radixd lo que necesita para servirla ({ $reason }). El nodo sigue como siempre. Arranca radixd de nuevo.
run-index-sync-error = El índice no sigue ahora al nodo: { $reason }. radixd lo sigue intentando desde la versión en la que está el índice; mientras dure, el mismo error se repite aquí como mucho una vez por hora.
run-index-pruned = El nodo ya ha podado la versión { $version }, la siguiente que necesita el índice { $dir }, así que el índice no puede ponerse al día. Para radixd, borra { $dir } y arráncalo de nuevo: con [index] start = "seed" (lo predeterminado) el índice se llena desde el estado actual del nodo; "genesis" necesita un nodo que guarde toda su historia. Al borrarlo se pierde la historia que el nodo ya no guarda. Hasta entonces la API responde «no sincronizado».
run-index-overtaken = El nodo ha podado la versión { $version }, la siguiente que necesita el índice { $dir }, antes de que el índice, recién llenado, pudiera ponerse al día. Llenarlo otra vez ahora acabaría igual, así que radixd no lo hace. El nodo tiene que guardar más historia; después, arranca radixd de nuevo y volverá a llenar el índice. Hasta entonces la API contesta «no sincronizado».
run-index-old-node = el nodo es de una compilación más antigua de la que necesita este radixd; actualiza el nodo
run-index-not-served = el nodo no le da su ledger a radixd, como las versiones oficiales; para tener la API, pon en java.dist_dir una compilación del fork del nodo de radixd y, si no la quieres, pon enabled = false en [index]
run-index-no-answer = el nodo no ha dado una página ({ $detail })
run-index-bad-page = la página del nodo no ha pasado una comprobación y no se ha usado nada de ella ({ $detail })
run-index-own-error = el índice no ha podido guardar la página del nodo ({ $detail })
run-index-not-built = [index] enabled está puesto, pero este radixd se compiló sin el índice (feature «index»); el nodo sigue sin su índice ni su API.
run-index-seeding = El índice está vacío: se llena desde la base de datos del nodo ({ $node }), que solo se lee. En mainnet, con 8 CPU, tarda unos 75 min y usa 1,2 GiB de memoria. Hasta que acabe, la API contesta «no sincronizado».
run-index-waiting = El índice espera: la base de datos del nodo ({ $node }) aún no tiene con qué llenarlo. Se llenará en cuanto lo tenga; hasta entonces la API contesta «no sincronizado».
run-index-not-fed = El índice no se llena: el nodo en { $node } no le da su ledger a radixd, como las versiones oficiales. El nodo funciona; la API contesta «no sincronizado». Para tener la API, pon en java.dist_dir una compilación del fork del nodo de radixd; si no la quieres, pon enabled = false en [index]. Se vuelve a preguntar al nodo solo.
run-index-catching-up = El índice se está poniendo al día con el nodo: versión { $version }, { $rate } versiones/s.
run-index-seeded = Índice lleno en { $minutes } min, en la versión { $version }; ahora sigue al nodo.
run-index-still-seeding = El índice se sigue llenando: van { $minutes } min y { $mib } MiB escritos.
run-index-in-step = El índice tiene todo lo que tiene el nodo (versión { $version }) y se mantiene al día con él.
run-api-fault = { $count ->
    [one] Una respuesta de la API falló con estado 500
   *[other] { $count } respuestas de la API fallaron con estado 500
} y el mensaje «{ $what }»{ $cause } (trace_id de la primera: { $trace }). El mismo fallo se repite aquí como mucho una vez por minuto.
run-submission-fault = { $count ->
    [one] No se pudo entregar una transacción al nodo
   *[other] No se pudieron entregar transacciones al nodo { $count } veces
}{ $cause }. radixd intenta entregar cada una hasta 5 veces, durante dos minutos y medio, y después la abandona: si para entonces el nodo no ha vuelto, hay que enviarla otra vez. El mismo fallo se repite aquí como mucho una vez por minuto.
run-connection-fault = { $count ->
    [one] La API no pudo aceptar una conexión
   *[other] La API no pudo aceptar { $count } conexiones
}{ $cause }. Lo sigue intentando. El mismo fallo se repite aquí como mucho una vez por minuto.
run-connections-full = { $count ->
    [one] Llegó una conexión a la API
   *[other] Llegaron { $count } conexiones a la API
} cuando ya estaban abiertas todas las que admite. Cede quien más tiene: se cierra una de las suyas por cada cliente que tenga menos. Las de esta máquina y las de tus proxies no se cierran nunca: mientras la llenen ellas, las demás esperan o se rechazan. Si esto sigue, mira cuántas abre tu proxy, si tienes uno; si no, puede que alguien esté abusando de la API. Se repite aquí como mucho una vez por minuto.
run-fault-ago = { $count ->
    [one] Ocurrió hace { $seconds } s.
   *[other] La primera vez fue hace { $seconds } s.
}
run-index-seed-error = No se pudo llenar el índice desde { $node }: { $reason }. radixd lo vuelve a intentar dentro de { $minutes } min, tras borrar lo que se escribió; hasta que se llene, la API contesta «no sincronizado».
run-index-cleared-leftovers = El índice tenía filas de un llenado anterior que no terminó; se han borrado y se empieza de nuevo.
run-index-cleared-other-format = El índice lo escribió un radixd que guardaba otras tablas; se ha borrado.
run-index-refilling = El nodo ya ha podado la versión { $version }, la siguiente que necesita el índice { $dir }: radixd vacía el índice y lo llena de nuevo desde el estado actual del nodo. Lo ocurrido antes deja de estar en el índice. Hasta que acabe, la API contesta «no sincronizado».
run-index-clear-error = No se pudo vaciar el índice: { $reason }. radixd lo vuelve a intentar dentro de { $minutes } min; hasta que el índice se llene, la API contesta «no sincronizado».
run-index-reopen-error = El índice no se abre: { $reason }. radixd lo vuelve a intentar dentro de { $minutes } min; hasta entonces la API contesta «no sincronizado».
run-index-no-node-db = El índice está vacío y [index] start = "seed", pero el .config del nodo no dice db.location: no hay de dónde sembrar. El índice no sigue al nodo. Pon db.location, o [index] start = "genesis", y arranca radixd de nuevo.
systemd-absolute-path = { $path } es una ruta relativa: indica la ruta absoluta de la configuración, porque systemd arranca el servicio desde /.
export-usage = Uso: export run --core-api=URL --network=RED --out=DIR [--max-segments=N] [--retries=N] | export verify --out=DIR [--core-api=URL --network=RED [--allow-pruning=FICHERO]] [--sample=N]
export-segment = Segmento { $index }: { $rows } versiones, { $mb } MB, { $seconds } s.
export-done = Exportación al día: { $segments } segmentos en el manifiesto.
export-bad-manifest = { $dir }/manifest.json no es un manifiesto de esta red: no se ha escrito nada.
export-cannot-write = No se pudo escribir en { $dir }: { $reason }.
export-failed = La exportación se ha parado: { $reason }. Vuelve a ejecutarla para seguir desde { $dir }/manifest.json.
export-verify-ok = Exportación verificada: { $segments } segmentos coinciden con el manifiesto (y con el nodo, si se pidió).
export-verify-failed = La verificación encontró { $findings } problemas en { $segments } segmentos (lista arriba).
export-allow-written = Poda permitida por debajo de la versión { $version }: escrito en { $path }.
export-allow-needs-node = --allow-pruning necesita --core-api y --network: antes hay que comprobar la copia con las filas del propio nodo. No se ha escrito nada.
export-allow-network = El nodo es de { $network } pero la copia es de { $manifest }. No se ha escrito nada.
export-allow-no-start = La copia no empieza en la versión 1, así que no puede sustituir al historial que el nodo borraría. No se ha escrito nada.
run-class-data-use = Arrancando el nodo con el archivo de datos de clases { $path }.
run-class-data-make = El nodo escribirá el archivo de datos de clases { $path } cuando se pare en orden; radixd lo usará desde su próximo arranque.
run-class-data-off = No se usa el archivo de datos de clases { $path }: { $reason }. El nodo funciona igual; solo tarda más en arrancar.
run-class-data-no-java = no se pudo mirar el programa java, su lib/modules o los jars del nodo ({ $detail })
run-class-data-bad-path = su ruta está vacía o tiene espacios
run-class-data-not-private = su carpeta y sus ficheros deben ser del usuario con el que corre radixd, y nadie más puede escribirlos
run-class-data-not-written = no se pudo preparar ({ $detail })
import-header =
    radixd.toml creado por "radix-cli import" a partir de { $unit }. No se ha cambiado nada de la instalación anterior.
    Guárdalo como /etc/radixd/radixd.toml, instala la unidad y cambia de servicio. El servicio viejo se para primero, para que nunca haya dos procesos con la misma clave:
      sudo radix-cli systemd unit --user={ $user } /etc/radixd/radixd.toml | sudo tee /etc/systemd/system/radixd.service
      sudo systemctl daemon-reload
      sudo systemctl disable --now { $old } && sudo systemctl enable --now radixd
    Para volver atrás:
      sudo systemctl disable --now radixd && sudo systemctl enable --now { $old }
import-header-second =
    radixd.toml de { $type } creado por "radix-cli import" a partir de { $unit }, para correr junto al nodo que ya está en /etc/radixd/radixd.toml, uno cada vez. No se ha cambiado nada de la instalación antigua.
    Guárdalo como /etc/radixd/{ $type }.toml e instala su unidad, que para radixd.service antes de arrancar (Conflicts=):
      sudo radix-cli systemd unit --user={ $user } /etc/radixd/{ $type }.toml | sudo tee /etc/systemd/system/radixd-{ $type }.service
      sudo systemctl daemon-reload
      sudo systemctl disable --now { $old }
    { $old } sigue instalado pero ya no arranca. Para usar este nodo en lugar del primero: radix-cli systemd start --type={ $type }
import-already = radixd ya ejecuta aquí un nodo de este tipo ({ $path }) y no se encontró ninguna unidad del otro tipo. Indica otra con --unit=FICHERO.
import-other-network = radixd ya ejecuta aquí un nodo de otra red ({ $path }): un segundo nodo tiene que ser de la misma red.
import-no-unit = Ninguna unidad de systemd arranca el bin/core del nodo en /etc/systemd/system ni en las carpetas de unidades de paquetes. Indícala con --unit=FICHERO (por ejemplo, una guardada en otro sitio o una que arranca el nodo con un script).
import-several-units = Hay varias unidades que arrancan el nodo: { $path }. Importa primero, con --unit=FICHERO, la que debe arrancar al encender la máquina; vuelve a ejecutar import y tomará la otra como segundo nodo.
import-no-exec-start = { $path } no tiene ExecStart en [Service]. No se ha hecho nada.
import-not-the-node = { $path } no arranca el bin/core del nodo, así que no es una unidad de un nodo Radix. No se ha hecho nada.
import-no-node-config = { $path } no tiene argumento -config= ni WorkingDirectory, así que no se encuentra el .config del nodo. No se ha hecho nada.
import-inline-environment = { $path } fija variables con Environment=. radixd lee las variables del nodo de un solo fichero: pásalas al EnvironmentFile y vuelve a ejecutar import.
import-several-environment-files = { $path } tiene más de un EnvironmentFile. radixd lee uno: júntalos y vuelve a ejecutar import.
import-unknown-network = { $path } no tiene network.id, o tiene uno que radixd no conoce (1 mainnet, 2 stokenet, 240 localnet). No se ha hecho nada.
run-password-twice = { $path } toma la contraseña del keystore de una credencial de systemd, pero el fichero de entorno (o el entorno de radixd) aún fija RADIX_NODE_KEYSTORE_PASSWORD. Quita esa línea, para que la contraseña esté en un solo sitio.
run-no-credentials = { $path } toma la contraseña del keystore de una credencial de systemd, pero radixd no se arrancó con ella. Arráncalo con la unidad que imprime "radix-cli systemd unit" (carga la credencial), o quita [java] keystore_password_credential.
key-info =
    Clave pública del nodo: { $key }
    Dirección del nodo:     { $address }
    Para registrar este nodo como validador de { $network }, abre este enlace, elige { $network } en la consola y firma con tu billetera:
      https://radix-community.genkipool.com/es/console/validator-create?publicKey={ $key }
key-info-unreachable = No se pudo leer la identidad del nodo en { $url }. ¿Está el nodo en marcha? La System API tiene que responder ahí.
doctor-level-ok = [ok]
doctor-level-warning = [aviso]
doctor-level-critical = [crítico]
doctor-config-ok = { $path } es válido.
doctor-config-warnings = { $path } es válido pero tiene avisos: ejecuta "config check { $path }" para verlos.
doctor-no-node-config = { $path } no indica el .config del nodo ([java] config_file), así que el nodo no puede arrancar.
doctor-apis-loopback = Las API del nodo solo escuchan en esta máquina.
doctor-api-exposed = La API { $api } escucha en { $address }, fuera de esta máquina. No tiene autenticación: déjala en 127.0.0.1, o limita con un cortafuegos quién puede llegar a ella.
doctor-env-private = Solo root y el nodo pueden leer { $path }.
doctor-env-readable = Cualquiera en esta máquina puede leer { $path } (permisos { $mode }), y puede contener secretos. Arréglalo con: chmod o-rwx { $path }
doctor-env-group = El grupo { $group }, que no es el del nodo, puede leer { $path }, y puede contener secretos. Arréglalo con: chgrp { $right } { $path }
doctor-folder-above = { $path } es de { $owner }, el usuario del nodo, y root edita ficheros en una carpeta de dentro: quien controle el nodo podría poner otra en su lugar. Arréglalo con: chown root:{ $owner } { $path } && chmod 0750 { $path }. Si es una carpeta que ese usuario necesita, como la suya personal, saca de ella los ficheros del nodo.
doctor-folder-owner = { $path } es de { $owner }, y root edita ficheros dentro: quien controle el nodo podría sustituirlos. Arréglalo con: chown root:{ $owner } { $path } && chmod 1770 { $path }. Para añadir un segundo nodo, init pide cerrarla más (0750).
doctor-password-in-env = { $path } guarda la contraseña del keystore en texto claro. Pásala a una credencial de systemd ([java] keystore_password_credential) y quita esa línea.
doctor-disk-ok = { $gb } GB libres donde está el ledger ({ $path }).
doctor-disk-low = Solo quedan { $gb } GB libres donde está el ledger ({ $path }). Libera espacio o poda.
doctor-disk-unknown = No se pudo saber cuánto espacio libre hay en { $path }.
doctor-index-present = Índice en { $dir }: radixd run lo sigue desde donde está. Si el nodo ya ha podado lo que le falta al índice, radixd run lo llena de nuevo desde el estado actual del nodo, o explica cómo hacerlo si no se llenó así; esta comprobación no puede saberlo.
doctor-index-will-seed = El índice { $dir } está vacío: radixd run lo sembrará desde la base del nodo ({ $node }), solo leyendo, si el nodo es el fork de radixd: uno oficial no puede alimentarlo (en mainnet, con 8 CPU, unos 75 min y 1,2 GiB; la API contesta «no sincronizado» mientras).
doctor-index-empty-genesis = El índice { $dir } está vacío y [index] start = "genesis": radixd run lo llenará desde la génesis por la Core API, días en mainnet (~2000 versiones/s), y solo si el nodo guarda todo su historial. Quita start para sembrarlo desde la base del nodo (unos 75 min con 8 CPU).
doctor-index-no-node-db = El índice { $dir } está vacío y el .config del nodo no dice db.location: radixd run no tendrá de dónde sembrarlo y el índice no seguirá al nodo. Pon db.location, o [index] start = "genesis".
doctor-index-node-db-missing = El índice { $dir } está vacío y no hay base del nodo en { $node } (¿el nodo no ha arrancado nunca, o db.location está mal?): el índice espera hasta que exista.
doctor-index-not-built = [index] enabled está puesto, pero este radixd se compiló sin el índice (feature «index»): no habrá índice ni API.
doctor-health-up = El nodo responde y está al día con la red.
doctor-health-other = El nodo responde, pero su salud es { $status }.
doctor-health-unreadable = El nodo responde a la comprobación de salud en { $url }, pero no con un estado de salud. ¿Hay otro programa en ese puerto?
doctor-health-unreachable = El nodo no responde a la comprobación de salud en { $url }. ¿Está en marcha?
# The mark between a number's whole part and its fraction.
decimal-mark = ,
doctor-memory = Memoria: { $total } GiB en total, { $available } GiB disponibles, { $swap } GiB de swap en uso.
doctor-memory-low = Queda menos del 10 % de la memoria disponible ({ $available } de { $total } GiB). Baja el heap de Java u otros servicios, o añade memoria.
doctor-swap-high = Más de la mitad del swap está en uso ({ $swap } GiB): un nodo que usa swap se queda atrás. Añade memoria o baja el heap de Java.
doctor-clock-synced = El reloj está sincronizado (NTP).
doctor-clock-unsynced = El reloj no está sincronizado: un validador con la hora mal propone tarde o lo ignoran. Activa NTP: timedatectl set-ntp true
doctor-clock-unknown = No se pudo saber si el reloj está sincronizado (timedatectl no respondió). Comprueba que NTP o chrony están en marcha.
doctor-p2p-listens = El nodo escucha en el puerto P2P { $port }. Desde fuera, comprueba que el cortafuegos deja llegar a los pares.
doctor-p2p-closed = Nadie escucha en el puerto P2P { $port }: los pares no pueden conectar. Revisa network.p2p.listen_port en el .config del nodo.
doctor-p2p-peers = Conexiones P2P: { $out } salientes, { $in } entrantes.
doctor-p2p-no-inbound = Ningún otro nodo ha conectado hacia este ({ $out } salientes, ninguna entrante): el puerto { $port } probablemente está cerrado desde Internet por un cortafuegos o NAT. Un nodo al que los demás no llegan no reenvía para la red; abre o redirige el puerto.
doctor-files-ok = El nodo puede abrir { $limit } archivos.
doctor-files-low = El nodo solo puede abrir { $limit } archivos; RocksDB necesita al menos { $min }. Pon LimitNOFILE={ $min } en su unidad systemd ("systemd unit" lo escribe).
doctor-files-unknown = No se pudo leer el límite de archivos abiertos del nodo (proceso { $pid }). Ejecuta doctor como root o como el usuario del nodo.
storage-ledger = Ledger en { $path }: { $gb } GB libres.
storage-ledger-unknown = El .config del nodo no dice dónde está el ledger (db.location).
storage-pruning-off = Poda del historial: no hay estado en { $path }. La poda está apagada o el nodo aún no la ha ejecutado.
storage-pruning-kept = La poda del historial guarda { $epochs } épocas; el historial se guarda desde la versión { $first }.
storage-pruning-no-permission = Espera permiso: radixd lo da cuando las copias exportadas de ese historial están verificadas.
storage-pruning-young = El ledger es más joven que la ventana que se guarda: aún no hay nada que podar.
storage-pruning-left = Quedan { $left } versiones por podar, hasta la versión { $target }.
storage-pruning-done = Al día: no queda nada por debajo de la ventana.
storage-pruning-last = Última poda hace { $minutes } min: { $pruned } transacciones en { $ms } ms.
storage-pruning-none-yet = Nada podado desde que arrancó el nodo.
storage-pruning-stale = La podadora pasó por última vez hace { $minutes } min: ¿está el nodo en marcha con la poda activada?
report-written = Informe escrito en { $path } ({ $bytes } bytes). Se han quitado direcciones, claves y nombres; léelo antes de compartirlo.
report-no-log = no se pudo leer el diario del servicio: ejecútalo como root o como miembro del grupo systemd-journal
report-no-metrics = las métricas del nodo no respondieron
init-unknown-version = init no conoce la versión del nodo { $version }. Versiones conocidas, con su sha256 fijado: { $known }.
init-no-unzip = La versión viene en ficheros zip y { $command } no está instalado: instálalo (apt install unzip) y vuelve a ejecutar init.
init-bad-hash = El fichero descargado de { $path } no es el publicado: su sha256 no coincide con el fijado. Se ha borrado y no se ha instalado nada de él.
init-no-tpm2 = Se pidió --tpm2, pero { $command } no puede sellar con un TPM2 aquí (no hay TPM2, faltan sus librerías tss2 o systemd 250). No se hizo nada más; ejecuta init sin --tpm2 para sellar solo con la clave de la máquina.
init-sealed-tpm2 = La contraseña del keystore queda sellada con el TPM2 de esta máquina: con otra placa, un TPM borrado o el disco en otra máquina no se puede abrir, y el nodo necesitará una clave nueva.
init-other-network = { $path } es un nodo de otra red: un segundo nodo en esta máquina tiene que ser de la misma red para compartir su ledger.
init-no-ledger = { $path } no fija db.location: no se sabe qué ledger compartiría el segundo nodo.
init-no-unit-user = { $path } no dice qué usuario ejecuta el nodo (User=): el segundo nodo debe correr como el dueño del ledger compartido.
init-next-pair = Siguiente: { $name } systemd start --type={ $type }. Comparte el ledger del nodo que ya hay: arrancar uno para el otro, y nunca corren a la vez. Tras un reinicio vuelve el primero.
systemd-no-type = Esta máquina no tiene un nodo { $type } instalado con init. Los tipos son full y validator.
init-shared-indexes = El ledger compartido tiene los índices en { $state }, y el nodo nunca los cambia sobre un ledger: ejecuta init sin --indexes, o con --indexes={ $state }.
init-dist-not-for-user = El usuario del nodo no puede ejecutar { $path }/bin/core ni leer su libcorerust.so: alguna carpeta por encima es privada (por ejemplo, la de otro nodo). Pon la distribución donde ese usuario llegue, o usa --version.
init-no-dist = No hay distribución del nodo en { $path }: debe contener bin/core.
init-no-library = Falta la librería nativa del nodo: { $path }. Pon libcorerust.so junto a bin/ en la distribución.
init-open-folder = El usuario del nodo puede cambiar { $path }, y root escribiría los ficheros del nodo ahí o en una carpeta de dentro, así que podría poner otros en su lugar. No se escribió ningún fichero del nodo. Cierra la carpeta (chown root { $path } && chmod 0750 { $path }; lo de dentro queda como está) y repite init.
init-shared-folder = Cualquiera puede escribir en { $path }, así que el usuario del nodo podría poner otros ficheros en lugar de los que root escribiría ahí. No se escribió ningún fichero del nodo. Elige una carpeta que solo root pueda cambiar, como --dir=/srv/radixd.
init-planted-link = { $path } es un enlace que no creó root: seguirlo daría al usuario del nodo la carpeta a la que apunta. Mira a dónde va; después bórralo, o hazlo de root (chown -h root: { $path }) si es tuyo, y repite init.
init-exists = { $path } ya existe: init nunca sustituye una instalación. Para un nodo que lleva babylon-nodecli, usa import.
init-no-random = No se pudieron leer bytes aleatorios de { $path } para la contraseña del keystore.
step-failed = Este paso falló: { $command }. Ejecútalo como root (sudo); no se hizo nada de lo que va después.
init-left = Lo dejó esta ejecución, bórralo antes de reintentar: { $path }
init-written = Escrito: { $path }
init-next-full = Siguiente: { $name } systemd start. El nodo crea su clave en el primer arranque y se sincroniza desde los nodos semilla.
init-next-validator = Siguiente: { $name } systemd start. Cuando esté sincronizado, { $name } key info da el enlace para registrar el validador.
systemd-started = El nodo responde: { $status }. Síguelo con { $name } status.
api-local = solo esta máquina
api-open = ABIERTA a la red
api-no-node-config = radixd.toml no dice dónde está el .config del nodo ([java] config_file). No se ha cambiado nada.
api-set-usage = Uso: api set <api> <IP[:puerto]> [--yes] [fichero]. No se ha cambiado nada.
api-unknown = No hay ninguna API llamada { $api }: usa core, system, prometheus, engine_state o metrics. No se ha cambiado nada.
api-bad-address = { $address } no es una dirección IP ni IP:puerto (no se aceptan nombres y el puerto no puede ser 0). No se ha cambiado nada.
api-unchanged = { $api } ya escucha en { $address }. No se ha cambiado nada.
api-port-taken = El puerto { $port } ya lo usa { $owner }. No se ha cambiado nada; elige otro puerto.
api-open-needs-yes = { $api } escucharía en { $address }, al alcance de la red. No se ha cambiado nada; repítelo con --yes si es lo que quieres, y permítelo en el cortafuegos solo a las máquinas que lo necesiten.
api-exposes-core = La Core API deja a quien llegue a ella leer el ledger y enviar transacciones, y las consultas pesadas pueden frenar el nodo.
api-exposes-system = La System API muestra el interior del nodo: sus pares, su configuración y su salud.
api-exposes-prometheus = La API de Prometheus muestra las métricas del nodo, que revelan su carga y sus pares.
api-exposes-engine_state = La Engine State API deja a quien llegue a ella leer el estado del ledger, y las consultas pesadas pueden frenar el nodo.
api-metrics-local-only = Las métricas de radixd solo escuchan en esta máquina por ahora, hasta que puedan pedir un token. No se ha cambiado nada; usa 127.0.0.1 o ::1.
api-config-refused = { $path } dejaría de ser válido con ese valor. No se ha cambiado nada.
api-set-done = { $api } escuchará en { $address } (cambiado { $path }; el anterior queda como { $path }.bak). Reinicia el nodo para aplicarlo: sudo radix-cli systemd restart
api-health-followed = radixd comprueba ahora la salud del nodo en { $url }, la nueva dirección de la System API.
systemd-start-slow = El servicio arrancó, pero el nodo aún no responde en { $url }. Mira journalctl -u { $unit }.
systemd-service-down = El servicio { $unit } no está en marcha. No hay nada más que esperar; mira journalctl -u { $unit } -n 50 para ver por qué.
systemd-node-stopped = El nodo Java se paró mientras arrancaba y radixd lo está reiniciando. No hay nada más que esperar; mira journalctl -u { $unit } -n 100 para ver por qué (disco lleno, una ruta mal o la contraseña del keystore, por ejemplo).
init-no-processor = No hay librería oficial del nodo para este procesador ({ $arch }): la versión trae una para x86_64 y aarch64 en Linux. No se escribió ningún fichero del nodo; da una distribución compilada para él con --dist.
run-reload-refused = No se recargó la configuración: { $reason } El nodo sigue con la que tiene.
run-reload-applied = Recargado: { $key } ha cambiado y se aplica ya.
run-reload-pending = Recargado. Estos ajustes han cambiado en el fichero y se aplican tras un reinicio (sudo radix-cli systemd restart): { $keys }. radix-cli status los lista.
run-reload-same = Recargado: no ha cambiado nada.
status-pending-restart = Pendiente de reinicio: { $keys } (sudo radix-cli systemd restart).
config-set-reload = Aplícalo con sudo systemctl reload radixd: algunos ajustes se aplican al momento; radix-cli status lista los que esperan a un reinicio.
update-installed = Instalada: { $version }
update-installed-unknown = Instalada: desconocida (el nodo no responde en { $url }).
update-latest = Última versión oficial: { $version } ({ $date }).
update-latest-unknown = No se pudo preguntar a GitHub por la última versión (sin red, o GitHub lo rechazó).
update-up-to-date = Al día.
update-available = Hay una actualización: sudo radix-cli update apply { $version }
update-not-pinned = Hay una actualización ({ $version }), pero este radix-cli aún no trae sus sumas de comprobación: actualiza primero radix-cli.
update-fork = El nodo usa el fork de radixd: una versión oficial lo sustituye, junto con sus mejoras, hasta que el fork se rehaga sobre esa versión.
update-usage = Uso: update check [fichero] | update apply <versión> [--yes] [fichero]. No se ha cambiado nada.
update-unknown-version = Este radix-cli no trae las sumas de comprobación de { $version } (conoce { $known }). No se ha cambiado nada.
update-already = El nodo ya usa { $version } desde { $path }. No se ha cambiado nada.
update-library-elsewhere = El nodo carga su librería nativa desde { $path }, no desde su distribución, así que una actualización podría dejar el código Java y la librería en versiones distintas. No se ha cambiado nada; haz que -Djava.library.path en { $env } empiece por la carpeta de la distribución.
update-validator-needs-yes = Es un validador: la actualización lo reinicia, unos 10 segundos sin propuestas. No se ha cambiado nada; repítelo con --yes, mejor justo después de una de sus propuestas.
update-older-needs-yes = { $version } es anterior a la versión en marcha. No se ha cambiado nada; repítelo con --yes para volver a ella.
update-other-running = { $unit }.service está en marcha, y el servicio de este nodo lo pararía para arrancar: solo funciona uno de los dos a la vez. No se cambió nada. Actualiza el que está en marcha ({ $path }) o páralo antes.
update-not-for-user = El usuario del nodo no puede abrir { $path }. No se ha cambiado de versión; la descarga queda ahí.
update-done = Actualizado a { $version }; el nodo responde. La distribución anterior queda en { $old }.
update-rolled-back = { $version } no arrancó sano, así que el nodo ha vuelto a { $old }. Lo que dijo el reinicio: { $reason }
update-rollback-failed = { $version } no arrancó sano y la vuelta atrás también falló ({ $reason }). Restáuralo a mano: dist_dir = { $old } en { $path } y la misma carpeta en -Djava.library.path de { $env }; después sudo radix-cli systemd restart.
update-half-written = No se pudo escribir { $path }, y no se ha podido devolver { $env } a como estaba: el código Java y la biblioteca nativa son ahora de versiones distintas. No reinicies el nodo antes de poner { $old } en dist_dir de { $path } y en la carpeta de -Djava.library.path de { $env }.
update-not-a-service = { $path } no lo arranca ninguna unidad de radixd (/etc/radixd/radixd.toml, full.toml o validator.toml), así que update no puede reiniciarlo. No se ha cambiado nada.
release-not-on-network = La versión del nodo { $version } no puede unirse a { $network }: esa red se reinició con un génesis que esa versión no conoce. No se ha cambiado nada.
snapshot-usage = Uso: ledger snapshot create <carpeta> --yes [fichero] | ledger snapshot verify <manifiesto> | ledger snapshot fetch --from=https://…|file:///… [--sha256=HEX] [--yes] [fichero]. No se ha cambiado nada.
snapshot-not-a-service = { $path } no lo ejecuta ninguna unidad de radixd (/etc/radixd/radixd.toml, full.toml o validator.toml), así que no se puede parar y arrancar su nodo para un snapshot. No se ha cambiado nada.
snapshot-no-node-config = { $path } no dice dónde está el .config del nodo ([java] config_file), así que no se encuentra el ledger. No se ha cambiado nada.
snapshot-no-ledger = { $path } no fija db.location, así que no se encuentra el ledger. No se ha cambiado nada.
snapshot-bad-folder = { $path } no es una carpeta existente fuera del ledger. No se ha cambiado nada.
snapshot-needs-program = Hace falta { $program }, que no está instalado: sudo apt install { $program }. No se ha cambiado nada.
snapshot-no-room = En { $path } no cabe: hacen falta unos { $gb } GB. No se ha cambiado nada.
snapshot-no-tip = El nodo no responde en sus API Core y System, así que no se pueden anotar la versión y la raíz de estado del snapshot. Arráncalo y vuelve a probar; no se ha cambiado nada.
snapshot-node-stopped = El nodo de { $path } no está en marcha, así que no se puede anotar su estado. Si otro nodo de esta máquina comparte su ledger y está en marcha, da la configuración de ese; si no, arranca este. No se cambió nada.
snapshot-create-needs-yes = Una copia coherente necesita el nodo parado mientras se empaqueta (minutos con un ledger pequeño, horas en mainnet). No se ha cambiado nada; repite con --yes.
snapshot-pack-failed = Ha fallado el empaquetado de la base (por ejemplo, disco lleno); se ha borrado el archivo a medias y el nodo ha vuelto a arrancar.
snapshot-wal-in-use = No se ha empaquetado nada: otro proceso sigue teniendo abierta la base del nodo en { $path }/state_manager (su LOCK está tomado), así que el servicio parado no es el único que la usa. Para ese proceso y vuelve a intentarlo.
snapshot-wal-conflict = No se ha empaquetado nada: un fichero del registro de escritura está a la vez en { $path }/state_manager/wal y en { $path }/state_manager, y solo tú puedes saber cuál es el actual. Aparta el antiguo y vuelve a intentarlo.
snapshot-wal-unread = No se ha empaquetado nada: no se pudieron mirar o mover los ficheros del registro de escritura de { $path }/state_manager ({ $reason }).
snapshot-write-failed = El archivo está listo, pero su manifiesto no se ha podido escribir en { $path }.
snapshot-created = Snapshot de la versión { $version } listo: { $path } ({ $gb } GB empaquetado). El nodo estuvo parado { $seconds } s.
snapshot-bad-manifest = { $value } no es un manifiesto de snapshot que lea este radix-cli. No se ha cambiado nada.
snapshot-bad-archive = { $value } no es un archivo que desempaquete este radix-cli (.tar.zst, .tar.lz4 o .tar.gz). No se ha cambiado nada.
snapshot-bad-sha256 = El sha256 de { $value } no es el esperado: está dañado o no es el publicado. No se ha usado.
snapshot-foreign-entry = El archivo lleva { $value }, fuera de la base del nodo (state_manager). No se ha usado: un snapshot nunca debe llevar pares, el almacén de seguridad, claves ni configuración.
snapshot-verified = { $path } coincide con su manifiesto y solo lleva la base: { $network }, versión { $version }.
snapshot-other-network = Ese snapshot es de { $value }, no de la red de este nodo. No se ha cambiado nada.
snapshot-needs-sha256 = { $value } no tiene manifiesto: da su sha256 con --sha256=HEX, de quien lo publica. No se ha cambiado nada.
snapshot-download-failed = Ha fallado la descarga de { $value }. No se ha cambiado nada.
snapshot-folder-closed = { $path } no la creó { $user }, el usuario del nodo, que es quien descarga ahí el snapshot y no puede escribir en ella. No se ha cambiado nada. Entrégasela con: chown -R { $user } { $path } y repite.
snapshot-fetched = { $path } está verificado. Para ponerlo en lugar de la base de { $ledger }, repite con --yes: el nodo se para mientras se desempaqueta, y su address_book y su consensus_safety_store se quedan como están.
snapshot-install-failed = { $reason } Se ha devuelto la base anterior. No se ha cambiado nada más.
snapshot-installed = El snapshot está en su sitio y el nodo responde. La base anterior queda en { $old }: bórrala cuando ya no la necesites.
snapshot-installed-stopped = El snapshot está en su sitio; el nodo estaba parado y sigue parado (arráncalo con radix-cli { $start }). La base anterior queda en { $old }.
snapshot-rolled-back = El nodo no volvió sano con el snapshot, así que se ha devuelto la base anterior. El snapshot queda en { $failed }. Lo que dijo el arranque: { $reason }
snapshot-rollback-failed = { $reason } Ha fallado devolver la base anterior, así que el nodo no se ha vuelto a arrancar. A mano: para el nodo, aparta { $state } si está ahí, mueve { $old } a { $state } y arranca el nodo.
snapshot-unpack-failed = Ha fallado el desempaquetado del snapshot.
snapshot-not-stopped = No se ha podido parar el nodo, así que no se ha tocado su base de datos. No se ha cambiado nada. Lo que dijo la parada: { $reason }
snapshot-in-use = No se tocó la base de datos de { $state }: otro proceso la tiene abierta (su LOCK está tomado), o no se pudo comprobar ({ $reason }). Puede ser el otro nodo que comparte este ledger, o uno arrancado a mano. Páralo y vuelve a intentarlo.
snapshot-not-moved = No se ha podido apartar { $state } (¿es un punto de montaje?), así que se ha dejado donde está. No se ha cambiado nada.
snapshot-back-not-started = El snapshot no se ha conservado y la base anterior está en { $state }, pero el nodo no ha vuelto a arrancar con ella. Lo que dijo el arranque: { $reason }
keystore-prompt = Contraseña del keystore del nodo radixd:
init-ask-password = La contraseña del keystore se escribe en cada arranque y nunca se guarda: radix-cli systemd start la pide aquí; tras reiniciar la máquina, respóndela con sudo systemd-tty-ask-password-agent. El primer arranque crea la clave con la contraseña que se escriba entonces, así que escríbela con cuidado.
systemd-no-password = El servicio { $unit } no pidió la contraseña del keystore en un minuto, o no se respondió. Mira journalctl -u { $unit } -n 50.
run-no-prompt = { $path } pide escribir la contraseña del keystore en cada arranque, pero radixd no lo ha arrancado la unidad que la pide. Arráncalo con la unidad que imprime "radix-cli systemd unit".
