# 0001 · Un binario con dos nombres: `radixd` y `radix-cli`

[English](0001-one-binary.md) · [Decisiones](README.es.md)

**Estado:** Aceptada (F1).

## Contexto

Quien opera la pila oficial instala y mantiene al día tres cosas: el nodo Java, el Babylon
Gateway con su base PostgreSQL y `babylon-nodecli` (Python) para administrarlos. Cada una tiene
su versión, su configuración y su forma de fallar.

## Decisión

Un solo ejecutable Rust se instala con dos nombres (`ln -s radixd radix-cli`): `radixd` para el
servicio (`radixd run`, bajo systemd) y `radix-cli` para las órdenes del operador. Los dos nombres
aceptan todas las órdenes; el nombre solo cambia cómo llaman los mensajes al programa. Las
operaciones del nodo (`node restart|stop|start`) y toda acción del servidor MCP nunca cambian el
estado del servicio por su cuenta: envían una petición por el socket de administración
(`/run/radixd/admin.sock`, modo 0600, quien llama se identifica con `SO_PEERCRED`), y el servicio
decide y lo anota antes en su registro de auditoría. Las órdenes que editan ficheros (`config set`,
`api set`, `update`, snapshots, `init`) actúan directamente, con los permisos de fichero del usuario
que las ejecuta. `systemd start|stop|restart` (root) y `update apply` reinician el nodo con
systemctl, fuera del registro de auditoría.

## Descartado

- **Una CLI aparte** (como `babylon-nodecli`): un segundo artefacto que firmar, instalar y
  mantener en la misma versión que el servicio.
- **Una API HTTP de administración**: un puerto que podría acabar abierto a la red; un socket
  Unix no puede.

## Consecuencias

- Un solo fichero que descargar, verificar y revertir; la CLI nunca es más vieja que el
  servicio.
- Todos los crates acaban en un binario, así que su tamaño y su tiempo de compilación son
  costes compartidos.
- `node restart|stop|start` solo funciona a través del servicio en marcha; las órdenes que solo
  leen ficheros (`config check`) funcionan también con el servicio parado.

## Cómo se comprueba

Puerta **Architecture**: `cli` es el único crate de la capa `app`. El modo 0600 del socket se
prueba en `crates/cli/tests/run/service.rs`; quién puede pedir qué, y el registro de auditoría,
en `crates/cli/src/admin_actions_tests.rs`.
