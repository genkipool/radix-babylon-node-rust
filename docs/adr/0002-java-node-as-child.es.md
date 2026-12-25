# 0002 · En el Bloque A, el nodo Java corre como proceso hijo

[English](0002-java-node-as-child.md) · [Decisiones](README.es.md)

**Estado:** Aceptada (F1). El Bloque B (F8–F13) sustituye el nodo Java pieza a pieza.

## Contexto

El proyecto tiene dos metas: un nodo sin el Babylon Gateway (Bloque A) y, después, un nodo
escrito solo en Rust (Bloque B). Reescribir el consenso, el P2P y el Radix Engine lleva años, y
un error ahí lo paga la red, no un solo operador.

## Decisión

`radixd run` arranca el nodo Babylon (el oficial `v1.4.x`, o el fork pequeño y documentado de
`v1.4.0.0` de este proyecto) como proceso hijo, vigila su salud por la System API, lo reinicia
cuando hace falta y, al parar, le da 60 s para cerrarse antes de matarlo. Todo lo que añade radixd
(índice, API, administración) vive a su lado, en Rust. Después, el Bloque B lleva las partes del
nodo a `radixd` de una en una, con la misma línea de órdenes, la misma configuración y los mismos
datos.

## Descartado

- **Reescribir antes el nodo entero**: nada útil hasta el final, y un código de consenso que
  nunca ha corrido en mainnet.
- **Mantener el Gateway y solo añadir herramientas alrededor**: deja la base PostgreSQL y el
  segundo servicio que el proyecto existe para quitar.
- **Dos servicios de systemd independientes**: radixd no podría decidir cuándo arranca y para
  el nodo, y el operador tendría que mantener dos unidades a la par.

## Consecuencias

- Los operadores se libran del Gateway ya, con el código de consenso que ya corre en mainnet.
- La memoria del nodo Java se sigue pagando hasta el Bloque B; radixd solo suma la suya, que
  tiene su propia prueba de presupuesto (`crates/cli/tests/memory_budget.rs`).
- El fork tiene que seguir cada versión oficial del nodo; por eso sus añadidos son pequeños.

## Cómo se comprueba

Las decisiones del supervisor son una máquina de estados pura (`crates/supervisor`: entra un
evento, sale una acción), probada sin proceso, incluida la espera de 60 s
(`supervisor/src/tests.rs`). Arrancar y parar un proceso hijo de verdad se prueba en
`crates/cli/tests/`.
