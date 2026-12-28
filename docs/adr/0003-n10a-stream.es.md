# 0003 · El ledger se lee de las tablas del propio nodo (stream N10a)

[English](0003-n10a-stream.md) · [Decisiones](README.es.md)

**Estado:** Aceptada (F1; SBOR en base64 desde F2).

## Contexto

radixd necesita cada transacción confirmada con su recibo, y una prueba de que los validadores
la firmaron. En `v1.4.0.0`, la ruta oficial `/core/stream/transactions` responde con un error si
el nodo no guarda el `LocalTransactionExecutionIndex`. Los snapshots oficiales y los
validadores no lo guardan, y en mainnet ocupa 132,5 GB (medido en un nodo completo).

## Decisión

El fork añade una ruta a la Core API, `/core/stream/ledger-transactions` (el «stream N10a»).
Recorre por páginas tablas que todo nodo ya tiene: la transacción en bruto, el recibo tal como
queda en el ledger (SBOR canónico) y los identificadores, con las raíces del ledger. El SBOR va en base64 estándar, no
en hex. radixd comprueba que cada página reconstruye esas raíces antes de indexar nada (el prototipo de
exportación de F3 aún no, ver el [modelo de amenazas](../security/threat-model.es.md#superficie-añadida-en-f3)); las firmas de los validadores aún no se comprueban.
`radixd` calcula los cambios de saldo a partir de los cambios de estado del recibo.

## Descartado

- **El `/core/stream/transactions` oficial**: necesita el índice de 132,5 GB, y por tanto
  resincronizar o un snapshot especial. Se conserva como referencia con la que comparar en las
  pruebas.
- **Abrir la RocksDB del nodo desde radixd para leer de forma continua**: un segundo juego de
  cachés y de memoria, y radixd atado al formato interno del nodo en cada lectura. Se usa una
  sola vez, para sembrar ([0005](0005-seed-from-node-db.es.md)).

## Consecuencias

- Funciona en cualquier nodo, también en uno arrancado desde un snapshot oficial, sin
  resincronizar.
- Las páginas en base64 ocupan el 67 % de lo que ocupan en hex, y un 14 % menos que la ruta
  oficial sobre la misma página de mainnet (medido sobre páginas reales de mainnet).
- Con gzip la ventaja casi desaparece: base64 ocupa un 7 % menos en una página reciente de mainnet,
  pero un 17 % más en la página de la génesis. radixd lee el stream por loopback sin comprimir,
  así que cuenta el tamaño sin comprimir; una transferencia comprimida pediría su propia medición.
- Lo que solo existe en el registro de ejecución local del nodo (por ejemplo, las comisiones
  pagadas) no viene en el stream: radixd calcula las comisiones y las propinas a partir del
  recibo.
- La ruta es parte del fork, así que se mantiene pequeña y se lleva a cada versión oficial.

## Cómo se comprueba

`crates/ledger-types` comprueba pruebas reales de mainnet y rechaza las alteradas o mal
formadas (`proof_kinds_tests.rs`). Las comisiones, propinas y saldos calculados son iguales a
los del propio nodo desde la génesis ([Fase F2](../phases/F2.es.md)).
