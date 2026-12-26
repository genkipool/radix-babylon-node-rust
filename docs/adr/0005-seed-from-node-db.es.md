# 0005 · Un índice vacío se siembra desde la base del nodo

[English](0005-seed-from-node-db.md) · [Decisiones](README.es.md)

**Estado:** Aceptada (F2). Por defecto: `[index] start = "seed"`.

## Contexto

Un índice vacío se podría llenar repitiendo el ledger desde la génesis por el stream
([0003](0003-n10a-stream.es.md)). A unas 2000 versiones por segundo, son unas 80 horas para
los 576 millones de versiones de mainnet (medido en un nodo completo de mainnet, diciembre de
2026).

## Decisión

Con el índice vacío, `radixd run` lanza un proceso hijo, `radixd index-seed`, que abre una sola
vez la RocksDB del nodo como instancia secundaria de solo lectura (con su registro de escritura
anticipada), lee el estado actual en una versión, escribe el índice en esa versión y termina.
Después radixd sigue el stream desde esa versión. Una siembra fallida no deja cursor, así que el
índice no se sigue, y se informa; radixd borra sus filas y vuelve a sembrar por sí solo, tras una
pausa que se dobla desde 1 minuto hasta 6 horas. Un nodo que aún no tiene base de datos, o ninguna
época en ella, no es un fallo: el índice lo espera, mirando cada 5 a 60 segundos. Nunca pasa a la
génesis por su cuenta. `start = "genesis"` conserva el camino lento.

Un índice escrito por un radixd que guardaba otras tablas, u otras filas en ellas, no se sigue: a
sus tablas nuevas les faltaría todo lo anterior a la actualización. El siguiente arranque lo vacía
y lo llena de nuevo como uno vacío. Lo que el nodo haya podado para entonces no vuelve.

## Descartado

- **Repetir desde la génesis por defecto**: unas 80 horas en mainnet antes de que la API pueda
  responder.
- **Sembrar dentro del proceso del servicio**: la memoria usada se quedaba en el servicio
  (medido en mainnet en [F2 §4](../phases/F2.es.md#4-mediciones-antes-y-después)).
- **Descargar un índice ya hecho**: un segundo artefacto que producir, firmar y del que fiarse,
  para lo que ya dan los datos del propio nodo.

## Consecuencias

- Tiempo de siembra en mainnet y pico del proceso hijo: [F3 §4](../phases/F3.es.md#4-mediciones-antes-y-después).
- La siembra lee el formato interno del nodo, el único acoplamiento que
  [0003](0003-n10a-stream.es.md) evita para la lectura continua. Cada versión oficial del nodo
  tiene que pasar las pruebas de la siembra antes de que radixd la admita.
- Lo que solo la historia puede dar (la suma de toda acuñación y quema) necesita los recibos del
  nodo desde la génesis; un nodo que los ha podado da el suministro exacto, pero a los
  totales acuñado y quemado de un fungible les falta lo que se quemó antes de su recibo más antiguo
  ([F2 §5](../phases/F2.es.md#5-limitaciones)).
- El pico crece con el ledger; a qué ritmo se estima en [F2 §5](../phases/F2.es.md#5-limitaciones).

## Cómo se comprueba

`crates/state-seed/tests/seed_from_node_db/` construye bases del nodo con sus *column families* y
comprueba cada tabla que escribe la siembra, y que una fila del nodo mal formada se rechaza. Que
una siembra fallida no deja cursor, que sus filas se borran y se vuelve a sembrar, y la espera a un
nodo nuevo: `cli/src/index_service_tests.rs` y `cli/src/index_seed_tests.rs`. Que un índice de otro formato se vacía:
`index-store/src/store_format_tests.rs`.
