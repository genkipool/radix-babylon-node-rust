# radix-babylon-node-rust

[English](README.md) · [Hoja de ruta](ROADMAP.es.md) · [Cambios](CHANGELOG.es.md) · [Colaborar](CONTRIBUTING.es.md) · [Documentación](docs/README.es.md) ·
[Arquitectura](docs/ARCHITECTURE.es.md) ·
[Fallos encontrados en el Gateway y el nodo oficiales](docs/OFFICIAL-ISSUES.es.md) ·
[Seguridad](SECURITY.es.md)

`radixd` es un programa para tener un nodo de la red Radix que contesta por sí mismo a billeteras, dApps
y exploradores. Hoy todos ellos preguntan al Babylon Gateway, un servicio aparte con su propia base de
datos. Con `radixd`, una app hace las mismas preguntas a tu nodo: solo cambia la dirección.

Hoy `radixd` arranca y vigila el nodo oficial, escrito en Java; más adelante lo sustituirá por código en
Rust. El mismo programa, con el nombre `radix-cli`, es la orden con la que se administra el nodo. [Cómo
encajan las piezas, dibujado](docs/ARCHITECTURE.es.md).

Es para operadores que quieran probarlo y para quien quiera revisar el código.

> **Experimental. No es para validadores.** Las fases F1 a F3 de la [hoja de ruta](ROADMAP.es.md)
> están hechas. `radixd` trabaja con la versión v1.4.x del nodo Java; para tener la API hace falta el
> [fork de este proyecto](docs/ARCHITECTURE.es.md#el-fork-del-nodo-java): el nodo oficial con unos
> pocos cambios. `radixd` funciona en un nodo completo de mainnet y allí ha dado servicio a una
> billetera real, pero no está auditado. No lo uses en un validador ni en un nodo que no puedas
> permitirte resincronizar.

## Qué da

| Área | Detalle |
|---|---|
| Instalación | `radix-cli init` crea un nodo desde cero; `import` prepara la configuración para pasar a `radixd` un nodo que gestiona `babylon-nodecli`, sin cambiarlo |
| Operación | Ver cómo está el nodo (`status`) y qué hay que arreglar (`doctor`); pararlo, arrancarlo o reiniciarlo (`node`); cambiar ajustes (`config`); ver y cambiar dónde escucha cada API (`api`), y ver el espacio en disco (`storage status`). Mensajes en español o en inglés, según `LANG` |
| Actualización | `update check\|apply`, con vuelta atrás automática a la versión anterior si el nodo no arranca correctamente |
| Snapshots | Copias del ledger, para no sincronizar un nodo desde el principio: `ledger snapshot create\|verify\|fetch` las crea, las comprueba y las descarga |
| Agentes | `radix-cli mcp` da a un agente de IA 11 herramientas para consultar el nodo y manejarlo. Las consultas no piden permiso; cada acción queda anotada, y los ajustes peligrosos no se pueden cambiar así |
| Índice y API | El ledger del nodo, verificado e indexado por `radixd`; todas las rutas del Gateway en `127.0.0.1:5208`, y para otras máquinas con `public_http` ([lista](docs/phases/F3.es.md#todas-las-rutas-de-la-api-del-gateway)) |

Las operaciones del nodo (`node restart|stop|start`) y toda acción del servidor MCP las decide el
servicio `radixd`, que antes las anota en un registro en el que solo se puede añadir, y las rechaza
si no puede escribir en él. Las órdenes que editan ficheros (`config set`, `api set`, `update`,
snapshots) actúan directamente, con los permisos de fichero del usuario que las ejecuta.
`systemd start|stop|restart` (root) y `update apply` reinician el nodo con systemctl, sin
anotarlo en ese registro.

Para informar de vulnerabilidades, consulta [`SECURITY.es.md`](SECURITY.es.md).

## Compilación y comprobaciones

Hace falta Rust, instalado con [rustup](https://rustup.rs), que descarga la versión que fija
`rust-toolchain.toml`, y un compilador de C++ con libclang: en Debian y Ubuntu,
`sudo apt install build-essential pkg-config clang libclang-dev`.

```sh
cargo build --release          # target/release/radixd
ln -s radixd target/release/radix-cli
cargo test --workspace
```

## Poner en marcha un nodo

La máquina necesita Linux con systemd y Java 17, y [tamaño suficiente](docs/guides/requirements.es.md).

```sh
sudo target/release/radixd init --network=stokenet --dist=DIR
sudo radix-cli systemd start                        # espera a que el nodo responda
sudo radix-cli status && sudo radix-cli doctor
curl -X POST -H 'content-type: application/json' -d '{}' \
  http://127.0.0.1:5208/status/gateway-status
```

`DIR` es la carpeta con el fork del nodo Java ([cómo
conseguirlo](docs/ARCHITECTURE.es.md#el-fork-del-nodo-java)). Hasta que el índice se llena por primera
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

## Los mismos ficheros que una versión publicada

`radixd` todavía no tiene ninguna versión publicada: por ahora hay que compilarlo. Cuando la haya, así se
comprueba que sus ficheros salen de este código.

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
`sha256sum`. Cada versión publicada llevará un fichero llamado `SHA256SUMS`: la línea con el mismo nombre de
fichero deberá mostrar el mismo `sha256sum`.

## Licencia

Licencia Radix 1.0 (`LICENSE`); atribuciones en `NOTICE.es`.
