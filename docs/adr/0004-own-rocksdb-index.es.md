# 0004 · radixd guarda su propio índice en RocksDB, no en PostgreSQL

[English](0004-own-rocksdb-index.md) · [Decisiones](README.es.md)

**Estado:** Aceptada (F2).

## Contexto

El Gateway guarda saldos, bóvedas, NFT, metadatos e historial en PostgreSQL, un segundo servidor
que instalar, ajustar, copiar y actualizar. radixd responde a las mismas rutas, y la meta es un
solo binario sin nada más que ejecutar ([0001](0001-one-binary.es.md)).

## Decisión

El índice es una base RocksDB embebida en el directorio de datos de radixd
(`/var/lib/radixd/index`), con una *column family* por tabla. Las claves de cada tabla se
ordenan para las lecturas que necesita una ruta. Cada tramo del ledger se escribe en un solo
lote atómico junto con el cursor. Toda escritura asigna un valor a una clave (nunca le suma),
así que repetir un tramo deja las tablas idénticas, y un tramo por detrás del cursor se salta.

## Descartado

- **PostgreSQL, como el Gateway**: el segundo servicio, con sus propias actualizaciones y
  copias, que este proyecto viene a eliminar.
- **Leer la RocksDB del propio nodo para cada respuesta**: ata cada ruta al formato interno del
  nodo, y el nodo no guarda historial de casi nada de lo que piden las rutas del Gateway.

## Consecuencias

- Nada que instalar junto a radixd, y una caída nunca deja medio lote.
- Se sigue escribiendo mientras se leen peticiones, así que cada petición lee un *snapshot* de
  RocksDB (`Store::view`); los lectores de `api-compat` solo aceptan esa vista, nunca el almacén.
- No hay lenguaje de consultas: cada ruta nueva necesita su orden de claves, así que una tabla
  se añade en la fase cuyas rutas la usan, con su siembra y su comparación con el Gateway.
- Sus costes tienen tope en el código: los búferes de escritura de todas las
  tablas juntas y el registro de escritura anticipada (WAL) en disco (`MEMTABLE_BUDGET` y
  `WAL_BUDGET` en `index-store/src/store.rs`), y `[index] api_read_threads` para las lecturas.

## Cómo se comprueba

`index-store/src/store_tests.rs` (`replaying_a_stretch_changes_nothing` y las pruebas de
lotes), y `api-compat/src/http/tests/while_following.rs` para peticiones leídas mientras se
confirman versiones. Las respuestas de la API se comparan con respuestas grabadas del Gateway de mainnet
(`scripts/qa/real-data-tests.sh`).
