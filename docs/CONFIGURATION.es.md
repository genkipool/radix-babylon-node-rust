# Referencia de configuración

[English](CONFIGURATION.md) · [Índice de la documentación](README.es.md)

Cada clave de `radixd.toml`, qué hace y su valor por defecto. `radix-cli init` y
`radix-cli import` escriben un fichero que funciona; esta página sirve para cambiarlo a mano.

`radixd.toml` es la única fuente de verdad. Comprobar un fichero sin aplicarlo:

```sh
radix-cli config check radixd.toml   # salida 0 válido, 1 válido con avisos, 2 rechazado
```

`config check` muestra cada clave con su valor y de dónde viene (fichero, entorno o valor por
defecto). Cualquier clave se puede cambiar con `RADIXD_<SECCIÓN>__<CLAVE>`, por ejemplo
`RADIXD_INDEX__API_READ_THREADS=2`. Una clave que el esquema no conoce se rechaza.

## Nivel superior

| Clave | Qué hace | Por defecto |
|---|---|---|
| `schema_version` | Versión del esquema del fichero, para migrarlo al actualizar. | `1`, obligatoria |
| `network` | `mainnet`, `stokenet` o `localnet`. | obligatoria |
| `node_type` | `validator` (solo consenso) o `full`. | obligatoria |
| `public_http` | Abre la API compatible con el Gateway a otras máquinas, en `public.bind`. Necesita el índice. | `false` |

## `[index]`: el índice de radixd y la API compatible con el Gateway

| Clave | Qué hace | Por defecto |
|---|---|---|
| `index.enabled` | Mantiene el índice y sirve la API. | `true` en `full`, `false` en `validator` |
| `index.dir` | Dónde vive el índice. | `/var/lib/radixd/index` |
| `index.api_bind` | `IP:puerto` donde escucha la API. Solo loopback: cualquier otra dirección se rechaza. | `127.0.0.1:5208` |
| `index.api_hosts` | Nombres `Host` a los que responde la API además de los de esta máquina; `"*"` responde a cualquiera. | ninguno |
| `index.api_read_threads` | Máximo de hilos con los que la API lee el índice, de 1 a `512`. | la mitad de los núcleos de esta máquina, como mínimo 1 |
| `index.start` | Cómo se llena un índice vacío: `seed` o `genesis`. | `seed` |

`seed` lee la base del propio nodo en su versión actual y después sigue la punta. `genesis`
transmite cada transacción por la Core API y necesita un nodo que haya guardado todo su
historial. Siembra: medida en [F3 §4](phases/F3.es.md#4-mediciones-antes-y-después); génesis: estimada en [ADR 0005](adr/0005-seed-from-node-db.es.md).
Tras una actualización que cambie lo que guarda el índice, `radixd run` lo vacía y lo llena de nuevo
de esta misma forma; hasta entonces todas las rutas contestan «no sincronizado» (500).

La comprobación de `Host` frena el *DNS rebinding*: una página web no puede llegar a la API a
través de un nombre que apunte a esta máquina.

## `[public]`: la API para otras máquinas

Solo se lee con `public_http` en `true`. Los programas de esta máquina siguen usando
`index.api_bind`, que no tiene ninguno de estos límites.

| Clave | Qué hace | Por defecto |
|---|---|---|
| `public.bind` | `IP:puerto` donde la API escucha para otras máquinas. | `[::]:5209`: todas las direcciones de esta máquina, IPv4 e IPv6 |
| `public.limits` | Da a cada cliente una parte del trabajo, 64 conexiones como máximo y tres peticiones en marcha a la vez. `false` quita las tres cosas. | `true` |
| `public.client_work_ms` | Milisegundos de hilo de lectura que tiene cada cliente por segundo. | un octavo de `index.api_read_threads` (125 por cada hilo) |
| `public.client_saved_ms` | Milisegundos de hilo de lectura que ahorra un cliente parado, para gastarlos de golpe. | diez veces `public.client_work_ms` |
| `public.trusted_proxies` | Direcciones o redes (`["192.0.2.0/24"]`) de tus proxies inversos de otras máquinas. | ninguno |
| `public.certificate` | Ruta absoluta de un fichero PEM: el certificado de tu nombre y, detrás, los que responden por él (el `fullchain.pem` de certbot). Va con `public.private_key`. | ninguno |
| `public.private_key` | Ruta absoluta del fichero PEM con la clave privada del certificado, sin contraseña (el `privkey.pem` de certbot). | ninguno |

- **El coste de una petición se mide**, no se estima: es el tiempo que ocupa hilos leyendo el índice
  o esperando al nodo. Quien ha gastado su parte recibe `429` y, en `Retry-After`, los segundos que
  debe esperar. Se trabaja como mucho en tres peticiones suyas a la vez, aunque cuelgue; las demás
  esperan su propio turno, nunca delante de las de otros. El turno dura hasta que la respuesta se
  ha enviado. Con límites o sin ellos, las respuestas a medio enviar ocupan un cuarto
  de GiB como máximo; pasado eso, la siguiente, si no es pequeña, se rechaza con `503`.
- **Si `public.bind` está ocupada** al arrancar `radixd`, se vuelve a intentar sola, con pausas de un
  minuto a una hora, y `radixd run` da el motivo; mientras, se contesta a los programas de esta máquina.
- **Un cliente** es una dirección IPv4 o un /64 de IPv6. Todos los clientes de una misma red (/24, o
  /48 en IPv6) comparten cuatro veces lo que tiene uno.
- **HTTPS** (TLS 1.2 o 1.3) necesita `public.certificate` y `public.private_key`; el usuario con el
  que corre `radixd` tiene que poder leer los dos ficheros. Se vuelven a leer cada minuto, así que un
  certificado renovado se usa sin reiniciar. Uno que no sirve nunca sustituye a uno que sí; si no
  sirve ninguno, la dirección pública no responde a nadie, nunca sin cifrar, y `radixd run` dice por
  qué. Abrir conexiones cifradas tiene su propia parte para cada cliente, un décimo de la otra; quien
  la gasta ve cerradas las siguientes. `doctor` comprueba los dos ficheros, y tanto él como
  `radixd run` avisan cuando el certificado está a punto de acabar (le queda un quinto de su tiempo,
  tres semanas como mucho) o ya ha caducado.
- **Con certbot**, cuyos ficheros solo lee root, haz que los entregue cada vez que consiga o renueve
  el certificado. Guarda esto como `/usr/local/sbin/radixd-certificate`, ejecutable, con el usuario
  con el que corre `radixd` en lugar de `radixdlt`, y pide el certificado una vez (certbot necesita
  el puerto 80):

  ```sh
  #!/bin/sh
  # Deja cada certificado nuevo donde lo lee radixd.
  set -e
  install -d -o radixdlt -m 700 /etc/ssl/radixd
  cd "$RENEWED_LINEAGE"
  install -o radixdlt -m 600 fullchain.pem privkey.pem /etc/ssl/radixd/
  ```

  ```sh
  certbot certonly --standalone -d api.example.org \
    --deploy-hook /usr/local/sbin/radixd-certificate
  ```

  Después, pon en `public.certificate` y `public.private_key` los dos ficheros de
  `/etc/ssl/radixd`.
- **Sin certificado habla HTTP sin cifrar**, y `doctor` lo avisa. En su lugar se puede poner delante
  un proxy inverso con el certificado: pon en `public.bind` una dirección a la que solo llegue el
  proxy. Solo habla HTTP/1.1; ese mismo proxy es la forma de ofrecer HTTP/2.
- **Detrás de un proxy inverso**, el cliente es la dirección que el proxy añade a `X-Forwarded-For`.
  A un proxy de esta máquina se le cree sin ponerlo en la lista; uno de otra máquina tiene que estar
  en `public.trusted_proxies`, o todos sus clientes compartirán un solo presupuesto. A cualquier
  otro no se le hace caso.

## `[java]`: el nodo Java que `radixd` ejecuta como hijo

| Clave | Qué hace | Por defecto |
|---|---|---|
| `java.dist_dir` | Directorio de la distribución del nodo (contiene `bin/core`). | lo escribe `init` |
| `java.config_file` | El fichero `.config` del nodo, que se pasa como `-config=`. | lo escribe `init` |
| `java.environment_file` | Se lee como el `EnvironmentFile=` de systemd: opciones de la JVM, ajustes de RocksDB. | lo escribe `init` |
| `java.health_url` | URL de salud de la System API del nodo. Déjala en la dirección local de la máquina: `radixd` reinicia un nodo al que no llega, y una dirección de red puede desaparecer con el nodo en marcha. | `http://127.0.0.1:3334/system/health` |
| `java.stop_grace_seconds` | Segundos que tiene el nodo al pararse antes de matarlo. | `60` |
| `java.class_data_archive` | Archivo de clases de la JVM (AppCDS): se crea en un arranque y acelera los siguientes. | sin poner: ninguno; `init` escribe `/var/lib/radixd/classes.jsa` |
| `java.working_dir` | Dónde empiezan las rutas relativas del nodo (como `logs/`). | sin poner: `java.dist_dir` |
| `java.keystore_password_credential` | La contraseña del almacén de claves como credencial de systemd. | lo escribe `init` |
| `java.keystore_password_file` | El nodo lee él mismo el fichero de la credencial. Solo puede hacerlo el fork del nodo de radixd. | sin poner: `false` |
| `java.keystore_password_prompt` | La contraseña se teclea en cada arranque en vez de guardarse. | sin poner: `false` |

`keystore_password_prompt` y `keystore_password_credential` se excluyen: `config check` rechaza
las dos a la vez. Sin ninguna, la contraseña está en el fichero de entorno.

## `[admin]`: el socket local de administración

| Clave | Qué hace | Por defecto |
|---|---|---|
| `admin.socket` | Socket Unix con el que hablan la CLI y el MCP, creado con modo 0600. | `/run/radixd/admin.sock` |
| `admin.audit_log` | Registro, solo de añadir, de cada acción pedida por el socket. Una acción que no se puede registrar se rechaza. | `/var/lib/radixd/admin-audit.jsonl` |

## `[metrics]`: el punto de Prometheus

`radixd` sirve sus propias métricas seguidas de las del nodo Java.

| Clave | Qué hace | Por defecto |
|---|---|---|
| `metrics.enabled` | Sirve el punto de métricas. | `true` |
| `metrics.bind` | `IP:puerto` donde escucha. Solo loopback, hasta que pueda pedir un token. | `127.0.0.1:3338` |
| `metrics.hosts` | Nombres `Host` a los que responde además de los de esta máquina; `"*"` responde a cualquiera. | ninguno |

## Claves aún sin efecto

Estas claves se aceptan y se comprueban ya, para que los ficheros escritos ahora sigan valiendo,
pero todavía nada las lee (F4–F5 de la [hoja de ruta](../ROADMAP.es.md)).

| Clave | Qué hará | Por defecto |
|---|---|---|
| `iroh.serve` | A quién atiende la conexión iroh: `off`, `private` o `public`. | `private` |
| `iroh.relay.enabled` | Ejecuta el relé iroh propio del operador. | `false` |
| `archive.enabled` | Guarda, exporta y sirve el historial completo. | `false` |
| `archive.destinations` | Adónde van el historial y los snapshots: `local`, `archive.org`, `huggingface`, `s3`. | `[]` |
| `snapshots.enabled` | Toma snapshots automáticos. | igual que `archive.enabled` |

Las combinaciones que van contra el propósito de un nodo (un validador que sirve a otros, por
ejemplo) generan un aviso, nunca un rechazo.
