# Registro de cambios

[English](CHANGELOG.md) · [README](README.es.md) · [Hoja de ruta](ROADMAP.es.md)

Para quien ya usa `radixd` y lo actualiza: qué cambia para él y qué tiene que hacer. Lo que se
construyó en cada fase está en su [página](docs/README.es.md#páginas). Aún no se ha publicado ninguna
versión de `radixd`, así que las entradas van por fases.

## F3 (diciembre de 2026)

**Al actualizar** ([cómo](docs/guides/install.es.md#qué-hacer-después))

- Han cambiado las tablas del índice. El primer arranque lo vacía y lo vuelve a llenar solo; la API
  contesta «no sincronizado» mientras tanto ([cuánto tarda](docs/phases/F3.es.md#4-mediciones-antes-y-después)).
- Un `radixd.toml` con `keystore_password_credential` y `keystore_password_prompt = true` a la vez
  ahora se rechaza: se excluyen. Deja uno.
- Una orden con la misma opción repetida se rechaza; antes ganaba la última sin avisar.
- Si compilabas `radixd` con `docker run` y `scripts/build/radixd.sh`, esa orden ya no funciona. Usa
  `scripts/build/release.sh release-files` ([cómo](README.es.md#los-mismos-ficheros-que-una-versión-publicada)).

**Nuevo**

- Todas las rutas de la API del Gateway ([lista](docs/phases/F3.es.md#todas-las-rutas-de-la-api-del-gateway)).
- La API se puede abrir a otras máquinas, con HTTPS y una parte del trabajo para cada cliente:
  [guía](docs/guides/open-the-api.es.md).
- `init` pone `radixd` en `/usr/local/bin`, con su enlace `radix-cli`, si no están.
- El fork del nodo Java tiene una versión publicada, así que ya no hace falta compilarlo:
  [cómo descargarla](https://github.com/genkipool/babylon-node/blob/HEAD/docs/guides/build.es.md#descargar-la-versión-publicada).
- `radix-cli version` dice 0.3.0; hasta ahora decía siempre 0.0.1.

**Cambiado**

- La guía de instalación dice ahora que un nodo que viene de `babylon-nodecli` necesita las dos partes del
  fork para tener la API. Antes solo nombraba `java.dist_dir`, y el nodo se quedaba con la biblioteca oficial
  ([cómo](docs/guides/install.es.md#pasar-un-nodo-que-gestiona-babylon-nodecli)).
- El índice responde sobre sus últimas 8 000 000 de versiones, no 1 000 000
  ([qué cuesta](docs/phases/F3.es.md#5-diferencias-con-el-gateway)).
- Con un nodo oficial, que no puede alimentar el índice, `radixd` ya no pasa horas llenando un índice que
  nunca seguiría el ledger: lo dice y lo deja vacío. Si el índice ya estaba lleno, `radixd` también lo dice.
- Con dos nodos en la máquina, `systemd stop` y `systemd restart` sin `--type` actúan sobre el que está
  funcionando. Antes iban siempre al primero: un `restart` lo arrancaba y paraba el otro.
- Llenar el índice gasta en mainnet cerca de la mitad de memoria en el pico, en el mismo tiempo
  ([cuánta](docs/guides/requirements.es.md#memoria)).
- Al arrancar muy por detrás de la red, o con el nodo aislado de ella, `radixd` podía dar por actual un
  ledger viejo y contestar con él. Ahora, si su última ronda tiene más de cinco minutos, contesta
  «no sincronizado» a quien pregunta por el presente.
- Al pararse, `radixd` aún contesta durante un cuarto de segundo lo que llega por las conexiones abiertas,
  y avisa de que se acaban. Antes, una petición enviada en ese momento podía quedarse sin respuesta.
