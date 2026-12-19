# Decisiones de arquitectura

[English](README.md) · [Índice de la documentación](../README.es.md)

Cada registro guarda una decisión que da forma al código: por qué se tomó, qué se descartó y
qué cuesta. Léelos antes de proponer deshacer una; [Arquitectura](../ARCHITECTURE.es.md)
muestra el resultado, estas páginas, los motivos.

| N.º | Decisión | Estado |
|---|---|---|
| [0001](0001-one-binary.es.md) | Un binario con dos nombres: `radixd` y `radix-cli` | Aceptada |
| [0002](0002-java-node-as-child.es.md) | En el Bloque A, el nodo Java oficial corre como proceso hijo | Aceptada |
| [0003](0003-n10a-stream.es.md) | El ledger se lee de las tablas del propio nodo (stream N10a) | Aceptada |
| [0004](0004-own-rocksdb-index.es.md) | radixd guarda su propio índice en RocksDB, no en PostgreSQL | Aceptada |
| [0005](0005-seed-from-node-db.es.md) | Un índice vacío se siembra desde la base del nodo | Aceptada |
| [0006](0006-crate-layers.es.md) | Los crates van por capas y los más bajos no hacen E/S | Aceptada |

## Cómo añadir uno

- Se añade un registro cuando un cambio es difícil de deshacer o un revisor preguntaría
  «¿por qué no X?»: un proceso, un almacén, un protocolo, una dependencia de las entrañas de
  otro proyecto o una capa nuevos.
- Siguiente número libre, un nombre corto, los dos idiomas (`NNNN-nombre.md` y
  `NNNN-nombre.es.md`).
- Secciones: Estado, Contexto, Decisión, Descartado, Consecuencias, Cómo se comprueba. Solo
  cifras medidas, diciendo de dónde salen.
- Un registro no se reescribe cuando la decisión cambia: uno nuevo lo sustituye y el viejo
  pasa a «Sustituida por NNNN».
