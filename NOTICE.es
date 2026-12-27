radix-babylon-node-rust

English: NOTICE

Este proyecto se publica con la Licencia Radix, versión 1.0 (ver LICENSE).

Deriva de los siguientes proyectos, e incorporará código de ellos; se conservan sus avisos y su
atribución:

- babylon-node (Radix Publishing Limited), Licencia Radix 1.0
  https://github.com/radixdlt/babylon-node
- radixdlt-scrypto (Radix Publishing Limited), Licencia Radix 1.0
  https://github.com/radixdlt/radixdlt-scrypto
- babylon-rocksdb-tuning (linuxx5046), un parche para babylon-node v1.4.0.0; la mayor parte de su
  código está en el fork de babylon-node que ejecuta radixd: compresión zstd, bloques más grandes,
  una caché de bloques compartida y un registro de escritura (WAL) acotado. Su repositorio no
  indica licencia propia
  https://github.com/linuxx5046/babylon-rocksdb-tuning
- hyperscale-rs (The Hyperscale Contributors), MIT o Apache-2.0, usado como referencia de diseño
  https://github.com/hyperscalers/hyperscale-rs

Las dependencias de Rust de terceros llevan sus propias licencias, que comprueba `cargo deny`
(deny.toml).
