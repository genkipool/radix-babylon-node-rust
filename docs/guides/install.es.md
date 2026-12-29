# Instalar un nodo

[English](install.md) · [Índice de la documentación](../README.es.md)

Cómo poner a funcionar un nodo con `radixd` en una máquina Linux con systemd: desde cero, o a partir
de uno que ya gestiona `babylon-nodecli`. `radixd` es experimental: no lo uses en un validador ni en
un nodo que no puedas permitirte volver a sincronizar.

## Qué necesitas

- Una máquina suficiente: [qué máquina necesita un nodo](requirements.es.md).
- `radixd`, [compilado](../../README.es.md#compilación-y-comprobaciones): `target/release/radixd`.
- El fork del nodo Java, descargado o compilado, en una carpeta que aquí se llama `DIR`:
  [cómo conseguir el fork](../ARCHITECTURE.es.md#el-fork-del-nodo-java). La versión oficial también
  sirve, pero no puede alimentar el índice, así que ese nodo no tiene API compatible con el Gateway.

## Un nodo nuevo

```sh
sudo target/release/radixd init --network=stokenet --dist=DIR
sudo radix-cli systemd start
```

`init` copia `radixd` a `/usr/local/bin`, donde lo busca el servicio, y crea un enlace a él llamado
`radix-cli`, salvo que ya estén.

`init` crea el usuario, los ficheros, la contraseña de la clave del nodo y el servicio; nunca
sustituye una instalación. `systemd start` espera a que el nodo responda. El nodo crea su clave en el
primer arranque y se sincroniza desde los nodos de la propia red.

| Opción de `init` | Qué cambia |
|---|---|
| `--network=mainnet` | La red. |
| `--version=VERSIÓN` | Descarga esa versión oficial y la comprueba, en lugar de `--dist`. Apaga el índice. |
| `--type=validator` | Un validador, que solo participa en el consenso: sin índice y sin API. |
| `--dir=DIR` | Dónde vive el nodo, en lugar de `/srv/radixd`. |
| `--tpm2`, `--ask-password` | La contraseña de la clave se sella con el TPM2 de la máquina, o se teclea en cada arranque y no se guarda nunca. |

## Comprobar que funciona

```sh
sudo radix-cli status
sudo radix-cli doctor
curl -X POST -H 'content-type: application/json' -d '{}' \
  http://127.0.0.1:5208/status/gateway-status
```

`status` dice cómo está el nodo, y `doctor`, qué hay que arreglar en la máquina o en la instalación;
no cambia nada. Los dos necesitan `sudo`, porque la configuración solo la leen root y el usuario del
nodo.

Hasta que el índice se llena por primera vez
([cuánto tarda](../phases/F3.es.md#4-mediciones-antes-y-después)), todas las rutas de la API
responden `NotSyncedUpError` (500). El registro del servicio dice cuándo empieza y cuándo acaba:

```sh
journalctl -u radixd -f
```

## Pasar un nodo que gestiona `babylon-nodecli`

`import` lee la instalación vieja y no cambia nada en ella. El nodo conserva su clave y sus datos.

```sh
sudo install -m 755 target/release/radixd /usr/local/bin/radixd
sudo ln -sf radixd /usr/local/bin/radix-cli
sudo radix-cli import > radixd.toml
head -8 radixd.toml
```

Las primeras líneas del fichero son los pasos que faltan, escritos para tu máquina: guardar el
fichero, instalar el servicio, parar el viejo, arrancar `radixd`, y cómo volver atrás. Síguelos en
ese orden: dos procesos no deben usar nunca la misma clave.

El fichero importado conserva el programa del nodo viejo, la versión oficial, que no puede alimentar
el índice: `radixd` lo ve, no lo llena y lo dice en su registro. Si no quieres la API, pon
`enabled = false` en `[index]`. Para tener la API, el nodo necesita las dos partes del fork, y cada parte se
indica en un fichero distinto: sigue [la guía del
fork](https://github.com/genkipool/babylon-node/blob/HEAD/docs/guides/build.es.md#si-radixd-ya-ejecuta-un-nodo-en-esta-máquina).
Uno de esos ficheros es el de entorno, que también lee el servicio viejo: para volver al servicio viejo,
deshaz antes tu cambio en el fichero de entorno.

## Un segundo nodo en la misma máquina

`init --type=` con el tipo que la máquina aún no tiene añade un segundo nodo, que comparte el ledger
del primero. Solo funciona uno a la vez: al arrancar uno se para el otro.

```sh
sudo radix-cli init --network=stokenet --dist=DIR --type=validator
sudo radix-cli systemd start --type=validator
```

Sin `--type`, `systemd stop` y `systemd restart` actúan sobre el que está funcionando, y
`systemd start` sobre el primero. Tras un reinicio de la máquina vuelve el primer nodo.

El segundo nodo tiene su propia configuración, `/etc/radixd/validator.toml` o
`/etc/radixd/full.toml`, y su propio servicio, `radixd-validator` o `radixd-full`. Una orden que
admite un fichero lee el del primer nodo si no le das otro:
`sudo radix-cli doctor /etc/radixd/validator.toml`.

## Qué hacer después

- Cambiar un ajuste: [referencia de configuración](configuration.es.md).
- Dejar que otras máquinas usen la API: [abrir la API](open-the-api.es.md).
- Actualizar el nodo: `sudo radix-cli update check` dice qué hay, y `sudo radix-cli update apply VERSIÓN
  --yes` lo instala, y vuelve atrás solo si el nodo no queda sano. Instala versiones oficiales, que
  sustituyen al fork.
- Actualizar `radixd`: lee el [registro de cambios](../../CHANGELOG.es.md), compila la versión nueva,
  ponla en su sitio con `sudo install -m 755 target/release/radixd /usr/local/bin/radixd` y ejecuta
  `sudo radix-cli systemd restart`, que también reinicia el nodo.
