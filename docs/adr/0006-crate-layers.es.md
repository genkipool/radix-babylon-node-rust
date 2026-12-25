# 0006 · Los crates van por capas y los más bajos no hacen E/S

[English](0006-crate-layers.md) · [Decisiones](README.es.md)

**Estado:** Aceptada (F3).

## Contexto

El workspace tiene muchos crates y crecerá en el Bloque B. Sin una regla, cualquier crate puede
acabar dependiendo de cualquier otro: un cambio llega entonces a sitios que nadie espera,
aparecen ciclos, y el código que decide (¿es válida esta página?, ¿qué filas cambia este
recibo?) se mezcla con el que lee discos y sockets, donde solo se puede probar despacio.

## Decisión

Cada crate pertenece a una capa, de la más baja a la más alta: base, stream, parts, derive, index,
services, app (`scripts/qa/architecture.txt`). Las dependencias normales de un crate son solo
crates de una capa inferior; sus pruebas pueden usar también su propia capa. `ledger-source`,
`ledger-types` e `ingest` no hacen E/S: los crates externos que usan salen de una lista
cerrada. El corpus de pruebas (`testdata`) solo puede ser una dependencia de pruebas.

## Descartado

- **Una regla escrita solo en un documento**: se rompe la primera vez que nadie mira; aquí una
  puerta hace fallar la QA.
- **Un crate por directorio sin orden**: Cargo rechaza los ciclos solo cuando ya existen, y
  nada impide que un crate puro empiece a leer ficheros.

## Consecuencias

- El código que decide se prueba con valores simples, rápido y sin nodo; los mismos crates se
  pueden llamar desde el nodo Rust del Bloque B.
- Un crate nuevo tiene que colocarse antes en una capa, lo que deja claro para qué sirve.
- Mover código entre capas es un cambio visible en `architecture.txt`, revisado como código.
- `stream` (F3) contiene solo `ledger-source`, bajo `parts`: la exportación del historial, que es
  una pieza de `parts`, lee el ledger a través de él, con las mismas comprobaciones de página que
  el seguidor en vez de una copia.
- `stream-client` (F3, una pieza de `parts`) es el único cliente HTTP del *stream*: `ledger-source`
  no hace E/S y `sync` solo se compila con el índice, así que la exportación y el seguidor
  comparten ahí el bucle del POST.

## Cómo se comprueba

La puerta **Architecture** (`scripts/qa/architecture.py`) lee el grafo real de dependencias con
`cargo metadata`. Su autoprueba le da grafos que rompen cada regla y tiene que ver fallar cada
uno.
