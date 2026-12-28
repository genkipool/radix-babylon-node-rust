# radix-babylon-node-rust

[English](README.md) · [Hoja de ruta](ROADMAP.es.md) · [Cambios](CHANGELOG.es.md) · [Colaborar](CONTRIBUTING.es.md) · [Documentación](docs/README.es.md) ·
[Arquitectura](docs/ARCHITECTURE.es.md) ·
[Fallos encontrados en el Gateway y el nodo oficiales](docs/OFFICIAL-ISSUES.es.md) ·
[Seguridad](SECURITY.es.md)

Para operadores de nodos que quieran probarlo y para revisores.

Un único binario en Rust, `radixd`, para ejecutar un nodo de Radix Babylon sin el Babylon Gateway
y, más adelante, sin la JVM. El mismo binario, invocado como `radix-cli`, es la CLI de
administración.

> **Experimental. No es para validadores.** Las fases F1 a F3 están hechas ([hoja de
> ruta](ROADMAP.es.md)): `radixd` supervisa el nodo Java de Babylon (v1.4.x; el índice necesita el
> pequeño fork de este proyecto, ver [El fork del nodo
> Java](docs/ARCHITECTURE.es.md#el-fork-del-nodo-java)) y le añade una CLI de operación, un socket
> de administración, un servidor MCP para agentes de IA, su propio índice del ledger y una API
> compatible con el Gateway, abierta solo a esta máquina salvo que el operador diga otra cosa.
> Funciona en un nodo completo de mainnet y allí ha dado servicio a una billetera real, pero no está
> auditado. No lo uses en un validador ni en un nodo que no puedas permitirte resincronizar.

## Qué da

| Área | Detalle |
|---|---|
| Instalación | `radix-cli init` crea un nodo desde cero; `import` lee uno que ya gestiona `babylon-nodecli` |
| Operación | `status`, `doctor`, `node restart\|stop\|start`, `config get\|set`, `api`, `storage status` (mensajes en español con `LANG=es_ES.UTF-8`) |
| Actualización | `update check\|apply`, con vuelta atrás automática a la versión anterior si el nodo no arranca correctamente |
| Snapshots | `ledger snapshot create\|verify\|fetch` con manifiesto y sumas de comprobación |
| Agentes | `radix-cli mcp`: 11 herramientas; las lecturas son libres, las acciones quedan auditadas y se rechazan para ajustes peligrosos |
| Índice y API | El ledger del nodo, verificado e indexado por `radixd`; todas las rutas del Gateway en `127.0.0.1:5208`, y para otras máquinas con `public_http` ([lista](docs/phases/F3.es.md#todas-las-rutas-de-la-api-del-gateway)) |

Las operaciones del nodo (`node restart|stop|start`) y toda acción del servidor MCP las decide el
servicio, se anotan antes en un registro de auditoría solo de añadido, y se rechazan si ese
registro no se puede escribir. Las órdenes que editan ficheros (`config set`, `api set`, `update`,
snapshots) actúan directamente, con los permisos de fichero del usuario que las ejecuta.
`systemd start|stop|restart` (root) y `update apply` reinician el nodo con systemctl, fuera del
registro de auditoría.

Para informar de vulnerabilidades, consulta [`SECURITY.es.md`](SECURITY.es.md).

## Compilación y comprobaciones

```sh
cargo build --release          # target/release/radixd
ln -s radixd target/release/radix-cli
cargo test --workspace
```

La versión de la toolchain está fijada en `rust-toolchain.toml`.

### Los mismos ficheros que una versión publicada

`scripts/build/release.sh` compila los ficheros de una versión, que funcionan en Ubuntu 22.04, en Debian 12
y en sistemas más nuevos. No los instala ni los publica. Necesita una máquina x86_64 con git y docker; no
usa el Rust de esa máquina. Este ejemplo deja los ficheros en la carpeta `release-files`:

```sh
scripts/build/release.sh release-files
```

| Fichero | Qué es |
|---|---|
| `radixd-x86_64` | `radixd` para x86_64 |
| `radixd-aarch64` | `radixd` para ARM de 64 bits (aarch64). Hasta ahora solo se ha ejecutado en un emulador, no en una máquina ARM, así que `radixd` todavía no es compatible con ARM |

Para compilar solo uno, escribe `x86_64` o `aarch64` al final de la orden.

El guion compila el *commit* en el que estás, sin los cambios que no hayas confirmado con `git commit`. El
mismo *commit* da siempre los mismos ficheros, byte a byte. Así puedes comprobar que los ficheros de una
versión publicada salen de este código. Ponte antes en el *commit* de esa versión, escribiéndola, por
ejemplo `v0.3.0`, en lugar de `VERSIÓN`:

```sh
git fetch origin --tags && git checkout --detach VERSIÓN
```

Después ejecuta `scripts/build/release.sh release-files`. Al acabar cada fichero, el guion muestra su
`sha256sum`. Cada versión publicada lleva un fichero llamado `SHA256SUMS`: la línea con el mismo nombre de
fichero debe mostrar el mismo `sha256sum`.

## Poner en marcha un nodo

```sh
sudo target/release/radixd init --network=stokenet --dist=DIR
sudo radix-cli systemd start                        # espera a que el nodo responda
sudo radix-cli status && sudo radix-cli doctor
curl -X POST -H 'content-type: application/json' -d '{}' \
  http://127.0.0.1:5208/status/gateway-status
```

`DIR` es una compilación del fork del nodo Java ([cómo
compilarlo](docs/ARCHITECTURE.es.md#el-fork-del-nodo-java)). Hasta que el índice se llena por primera
vez, todas las rutas de la API responden `NotSyncedUpError` (500). `radix-cli help` lista todas las
órdenes y opciones.

La [guía de instalación](docs/guides/install.es.md) explica cada paso, las demás opciones, cómo pasar
un nodo que gestiona `babylon-nodecli` y cómo volver atrás.

## Configuración

`radixd.toml` es la única fuente de verdad. Hay dos tipos de nodo, `validator` (solo consenso) y
`full`; lo demás que puede hacer un nodo, como servir la API, son opciones del nodo
completo. Para validar un fichero sin aplicarlo:

```sh
radix-cli config check radixd.toml   # salida 0 válido, 1 válido con avisos, 2 rechazado
```

```toml
schema_version = 1
network = "stokenet"
node_type = "full"

[index]
api_read_threads = 2   # por defecto: la mitad de los núcleos
```

Cada clave, qué hace y su valor por defecto: [Referencia de configuración](docs/guides/configuration.es.md).
La API escucha solo en esta máquina salvo con `public_http = true`, que abre una segunda dirección
con límites por cliente: [cómo abrirla](docs/guides/open-the-api.es.md). `iroh.*`, `archive.*` y `snapshots.enabled` se aceptan y se comprueban ya,
para que los ficheros escritos hoy sigan valiendo, pero aún no hacen nada (F4–F5).

## Licencia

Licencia Radix 1.0 (`LICENSE`); atribuciones en `NOTICE.es`.
