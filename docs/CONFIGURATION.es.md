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

Una puerta mantiene esta página al día con el código (`scripts/qa/config-docs.py`): cada clave
del esquema tiene su fila, cada fila es una clave y cada constante de
`crates/config/src/model/defaults.rs` está en la fila de su clave. La prueba
`crates/config/tests/docs_defaults.rs` compara cada valor por defecto de abajo, también los
calculados, con el que usa el código para un fichero mínimo `full` y otro `validator`.

## Nivel superior

| Clave | Qué hace | Por defecto |
|---|---|---|
| `schema_version` | Versión del esquema del fichero, para migrarlo al actualizar. | `1`, obligatoria |
| `network` | `mainnet`, `stokenet` o `localnet`. | obligatoria |
| `node_type` | `validator` (solo consenso) o `full`. | obligatoria |
| `public_http` | Abre la API compatible con el Gateway a la red. Aún sin efecto. | `false` |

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
historial. Siembra: medida en [F2 §4](phases/F2.es.md#4-mediciones-antes-y-después); génesis: estimada en [ADR 0005](adr/0005-seed-from-node-db.es.md).

La comprobación de `Host` frena el *DNS rebinding*: una página web no puede llegar a la API a
través de un nombre que apunte a esta máquina.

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
pero todavía nada las lee (F3–F5 de la [hoja de ruta](../ROADMAP.es.md)). `public_http` (nivel superior)
tampoco tiene efecto aún: la API sigue en loopback diga lo que diga.

| Clave | Qué hará | Por defecto |
|---|---|---|
| `iroh.serve` | A quién responde el extremo iroh: `off`, `private` o `public`. | `private` |
| `iroh.relay.enabled` | Ejecuta el relé iroh propio del operador. | `false` |
| `archive.enabled` | Guarda, exporta y sirve el historial completo. | `false` |
| `archive.destinations` | Adónde van el historial y los snapshots: `local`, `archive.org`, `huggingface`, `s3`. | `[]` |
| `snapshots.enabled` | Toma snapshots automáticos. | igual que `archive.enabled` |

Las combinaciones que van contra el propósito de un nodo (un validador que sirve a otros, por
ejemplo) generan un aviso, nunca un rechazo.
