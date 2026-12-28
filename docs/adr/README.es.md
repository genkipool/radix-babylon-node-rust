# Decisiones de arquitectura

[English](README.md) · [Índice de la documentación](../README.es.md)

Cada página explica una decisión importante sobre cómo está hecho `radixd`: por qué se tomó, qué
opciones se descartaron y qué inconvenientes tiene. Si quieres proponer cambiar alguna, lee antes su
página. [Arquitectura](../ARCHITECTURE.es.md) describe cómo es `radixd`; aquí se explica por qué.

| N.º | Decisión | Estado |
|---|---|---|
| [0001](0001-one-binary.es.md) | Un binario con dos nombres: `radixd` y `radix-cli` | Aceptada |
| [0002](0002-java-node-as-child.es.md) | En el Bloque A, el nodo Java corre como proceso hijo | Aceptada |
| [0003](0003-n10a-stream.es.md) | El ledger se lee de las tablas del propio nodo (stream N10a) | Aceptada |
| [0004](0004-own-rocksdb-index.es.md) | radixd guarda su propio índice en RocksDB, no en PostgreSQL | Aceptada |
| [0005](0005-seed-from-node-db.es.md) | Un índice vacío se siembra desde la base del nodo | Aceptada |
| [0006](0006-crate-layers.es.md) | Los crates van por capas y los más bajos no hacen E/S | Aceptada |
