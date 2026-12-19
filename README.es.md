# radix-babylon-node-rust

[English](README.md) · [Hoja de ruta](ROADMAP.es.md) · [Documentación](docs/README.es.md) ·
[Arquitectura](docs/ARCHITECTURE.es.md) · [Trabajar en este repositorio](AGENTS.es.md) ·
[Seguridad](SECURITY.es.md)

Para operadores de nodos que quieran probarlo y para revisores.

Un único binario en Rust, `radixd`, para ejecutar un nodo de Radix Babylon sin el Babylon Gateway
y, más adelante, sin la JVM. El mismo binario, invocado como `radix-cli`, es la CLI de
administración.

> **Experimental. No es para validadores.** Fase F3, en desarrollo: `radixd` supervisa el nodo
> Java de Babylon (v1.4.x; el índice necesita el pequeño fork de este proyecto, ver
> [El fork del nodo Java](docs/ARCHITECTURE.es.md#el-fork-del-nodo-java)) y le añade una CLI de
> operación, un socket de administración, un servidor MCP para agentes de IA, su propio índice del
> ledger y una API compatible con el Gateway en loopback. Ha funcionado con un nodo completo de mainnet en laboratorio, pero no está
> auditado. No lo uses en un validador ni en un nodo que no puedas permitirte resincronizar.

## Qué da

| Área | Detalle |
|---|---|
| Instalación | `radix-cli init` crea un nodo desde cero; `import` lee uno que ya gestiona `babylon-nodecli` |
| Operación | `status`, `doctor`, `node restart\|stop\|start`, `config get\|set`, `api`, `storage status` (mensajes en español con `LANG=es_ES.UTF-8`) |
| Actualización | `update check\|apply`, con vuelta atrás automática a la versión anterior si el nodo no arranca sano |
| Snapshots | `ledger snapshot create\|verify\|fetch` con manifiesto y sumas de comprobación |
| Agentes | `radix-cli mcp`: 11 herramientas; las lecturas son libres, las acciones quedan auditadas y se rechazan para ajustes peligrosos |
| Índice y API | El ledger del nodo, verificado e indexado por `radixd`; rutas de lectura del Gateway en `127.0.0.1:5208` ([lista](ROADMAP.es.md#f3-en-curso-rama-f3-aún-sin-publicar)) |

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
QA_GROUP=lint ./scripts/qa/all.sh   # puertas rápidas; también tests, coverage; informe en target/qa/report.json
```

La QA completa (`./scripts/qa/all.sh`) ejecuta además el grupo `local`, que necesita un conjunto
de datos de nodos reales que no es público (`RADIXD_REAL_DATA`, `RADIXD_RECORDINGS`); la ejecutan
los mantenedores antes de cerrar una fase.

La versión de la toolchain está fijada en `rust-toolchain.toml`.

Los binarios de publicación para otras máquinas se compilan en Ubuntu 22.04, por lo que necesitan
como máximo glibc 2.35 (Ubuntu 22.04+, Debian 12+). `ARCH=aarch64` compila de forma cruzada para
ARM de 64 bits (Raspberry Pi 4/5, servidores ARM) y comprueba el resultado bajo qemu-user; aún no
se ha ejecutado en hardware ARM real, por lo que ARM todavía no está soportado:

```sh
docker run --rm -e ARCH=aarch64 -v "$PWD":/src:ro -v radixd-build:/cache \
  -v "$PWD/target/dist":/out ubuntu:22.04 bash /src/scripts/build/radixd.sh
```

## Poner en marcha un nodo

```sh
sudo radix-cli init --network=stokenet --dist=DIR
sudo radix-cli systemd start                        # espera a que el nodo responda
sudo radix-cli status && sudo radix-cli doctor
curl -X POST -H 'content-type: application/json' -d '{}' \
  http://127.0.0.1:5208/status/gateway-status
```

`DIR` es una compilación del fork del nodo Java ([cómo
compilarlo](docs/ARCHITECTURE.es.md#el-fork-del-nodo-java)); `--version=VERSIÓN` descarga en cambio
la versión oficial, que no puede alimentar el índice, así que `init` lo apaga (`[index] enabled =
false`). `status` y `doctor` necesitan `sudo`: la configuración solo la leen root y el usuario del
nodo (0640). Hasta que acaba la primera siembra del índice ([medida en
F2](docs/phases/F2.es.md#4-mediciones-antes-y-después)) todas las rutas de la API responden
`NotSyncedUpError` (500); el registro del servicio (`journalctl -u radixd`) dice cuándo empieza y
cuándo acaba la siembra. `radix-cli help` lista todas las órdenes y opciones.

Para pasar un nodo que gestiona `babylon-nodecli`, `import` imprime un `radixd.toml` cuyas primeras
líneas dan los pasos que faltan: instalar la unidad, parar el servicio viejo, arrancar `radixd` y
cómo volver atrás.

```sh
radix-cli import > radixd.toml && head -8 radixd.toml
```

## Configuración

`radixd.toml` es la única fuente de verdad. Hay dos tipos de nodo, `validator` (solo consenso) y
`full`; el resto son opciones del nodo completo. Para validar un fichero sin aplicarlo:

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

Cada clave, qué hace y su valor por defecto: [Referencia de configuración](docs/CONFIGURATION.es.md).
`public_http`, `iroh.*`, `archive.*` y `snapshots.enabled` se aceptan y se comprueban ya, para que
los ficheros escritos hoy sigan valiendo, pero aún no hacen nada (F3–F5): la API escucha solo en
loopback diga lo que diga `public_http`.

## Desarrollo

```sh
git config core.hooksPath .githooks   # pre-commit: las puertas rápidas de .githooks/pre-commit (ver AGENTS.es.md)
```

El hook necesita `gitleaks`, `jq` y `python3`. Reglas y puertas: [AGENTS.es.md](AGENTS.es.md).

## Licencia

Licencia Radix 1.0 (`LICENSE`); atribuciones en `NOTICE`.
