# radix-babylon-node-rust

[English](README.md) · [Hoja de ruta](ROADMAP.es.md) · [Seguridad](SECURITY.es.md) · [Fallos encontrados en el Gateway y el nodo oficiales](docs/OFFICIAL-ISSUES.es.md)

Un único binario en Rust, `radixd`, para ejecutar un nodo de Radix Babylon sin el Babylon Gateway
y, más adelante, sin la JVM. El mismo binario, invocado como `radix-cli`, es la CLI de
administración.

> **Experimental. No es para validadores.** `radixd` supervisa el nodo Java oficial (v1.4.x) y le
> añade una CLI de operación, un socket de administración y un servidor MCP para agentes de IA. No
> está auditado. No lo uses en un validador ni en un nodo que no puedas permitirte resincronizar.

**Estado (diciembre de 2026):** F1 está terminada y es lo que contiene `main`. F2 (índices y las
primeras rutas compatibles con el Gateway) está cerrada en la rama
[`f2`](../../tree/f2); ya sirve las rutas de estado del Gateway desde su propio índice junto a un
nodo completo de mainnet. F3 (el resto de la API compatible con el Gateway) está en curso en la rama
[`f3`](../../tree/f3). Cada fase tiene su propia rama ([docs/BRANCHES.es.md](docs/BRANCHES.es.md));
la [hoja de ruta](ROADMAP.es.md) detalla las rutas, las mediciones y lo que falta.

## Qué da F1

| Área | Detalle |
|---|---|
| Instalación | `radix-cli init` crea un nodo desde cero; `import` lee uno que ya gestiona `babylon-nodecli` |
| Operación | `status`, `doctor`, `node restart\|stop\|start`, `config get\|set`, `api`, `storage status` (mensajes en español con `LANG=es_ES.UTF-8`) |
| Actualización | `update check\|apply`, con vuelta atrás automática a la versión anterior si el nodo no arranca sano |
| Snapshots | `ledger snapshot create\|verify\|fetch` con manifiesto y sumas de comprobación |
| Agentes | `radixd mcp`: 11 herramientas; las lecturas son libres, las acciones quedan auditadas y se rechazan para ajustes peligrosos |

Toda acción que cambia el nodo (reiniciar, parar, arrancar, cambiar un ajuste) la decide el
servicio, se anota antes en un registro de auditoría solo de añadido, y se rechaza si ese registro
no se puede escribir.

Para informar de vulnerabilidades, consulta [`SECURITY.es.md`](SECURITY.es.md).

## Compilación y comprobaciones

```sh
cargo build --release          # target/release/radixd
ln -s radixd target/release/radix-cli
./scripts/qa/all.sh            # todas las puertas de calidad; escribe target/qa/report.json
```

La versión de la toolchain está fijada en `rust-toolchain.toml`.

Los binarios de publicación para otras máquinas se compilan en Ubuntu 22.04, por lo que necesitan
como máximo glibc 2.35 (Ubuntu 22.04+, Debian 12+). `ARCH=aarch64` compila de forma cruzada para
ARM de 64 bits (Raspberry Pi 4/5, servidores ARM) y comprueba el resultado bajo qemu-user; aún no
se ha ejecutado en hardware ARM real, por lo que ARM todavía no está soportado:

```sh
docker run --rm -e ARCH=aarch64 -v "$PWD":/src:ro -v radixd-build:/cache \
  -v "$PWD/target/dist":/out ubuntu:22.04 bash /src/scripts/build/radixd.sh
```

## Configuración

`radixd.toml` es la única fuente de verdad. Hay dos tipos de nodo, `validator` (solo consenso) y
`full`; el resto son opciones del nodo completo. Para validar un fichero sin aplicarlo:

```sh
radix-cli config check radixd.toml   # salida 0 válido, 1 válido con avisos, 2 rechazado
```

| Clave | Valores | Por defecto |
|---|---|---|
| `schema_version` | `1` | obligatoria |
| `network` | `mainnet`, `stokenet`, `localnet` | obligatoria |
| `node_type` | `validator`, `full` | obligatoria |
| `public_http` | `true`, `false` (puerto HTTPS compatible con el Gateway) | `false` |
| `index.enabled` | `true`, `false` | `true` en `full`, `false` en `validator` |
| `iroh.serve` | `off`, `private`, `public` | `private` |
| `iroh.relay.enabled` | `true`, `false` | `false` |
| `archive.enabled` | `true`, `false` | `false` |
| `archive.destinations` | lista de `local`, `archive.org`, `huggingface`, `s3` | `[]` |
| `snapshots.enabled` | `true`, `false` | igual que `archive.enabled` |

```toml
schema_version = 1
network = "stokenet"
node_type = "full"

[iroh]
serve = "private"
```

Cualquier clave se puede sobrescribir con `RADIXD_<SECCIÓN>__<CLAVE>`, por ejemplo
`RADIXD_IROH__SERVE=public`; `config check` muestra de dónde procede cada valor. Las combinaciones
contrarias al propósito de un nodo (por ejemplo, un validador sirviendo a terceros) producen un
aviso, pero nunca se rechazan.

## Desarrollo

```sh
git config core.hooksPath .githooks   # pre-commit: secretos, datos personales, ficheros rastreados, formato
                                      # commit-msg: nada de trabajo en una fase cerrada (docs/BRANCHES.es.md)
```

## Licencia

Licencia Radix 1.0 (`LICENSE`); atribuciones en `NOTICE`.
