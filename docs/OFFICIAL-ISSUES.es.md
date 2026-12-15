# Fallos encontrados en el Gateway y el nodo oficiales

Mientras construimos `radixd` lo comparamos, respuesta a respuesta, con el Babylon Gateway
oficial (C#, v1.10.7, el que sirve mainnet) y usamos el nodo oficial (`babylon-node`
v1.4.0.0). Esta página recoge los fallos de esos componentes oficiales que hemos encontrado y
qué hace `radixd` (o nuestro fork del nodo) en su lugar.

**Qué entra en la lista.** Solo fallos reproducidos contra el servicio oficial en vivo o con el
código oficial, cuya causa hemos localizado o cuya respuesta contradice las propias reglas de
la API oficial. Cuando no sabemos la causa, lo decimos. Lo que comprobamos y resultó *no* ser
un fallo está en la última sección, para que nadie lo vuelva a informar.

Versión en inglés: [OFFICIAL-ISSUES.md](OFFICIAL-ISSUES.md).

## Resumen

| # | Componente | Fallo | Estado en `radixd` / fork |
|---|---|---|---|
| G1 | Gateway | `at_ledger_state` por `epoch` + `round` rechaza todas las rondas salvo la primera de la época | Responde cualquier ronda |
| G2 | Gateway | `account_address: null` da 500 en vez de 400 | 400, como si faltara el campo |
| G3 | Gateway | El paquete Package en `state_version` 1 da 500 | No se imita (ver entrada) |
| G4 | Gateway | Una dirección `account_` cuyos datos no miden 30 bytes da 500 (según el código, también una `identity_`) | 404 `EntityNotFoundError`, como cualquier dirección que no nombra nada |
| G5 | Gateway | Un JSON anidado 32 niveles (o un error a esa profundidad) da 500 salvo que venga otro error menos profundo | 400 con todos los errores |
| N1 | Nodo | `MemoryLeakDetector` lanza `NullPointerException` en cada recolección con cualquier recolector que no sea G1 | Corregido en el fork del nodo |

---

## G1 · Gateway: `at_ledger_state` por época y ronda solo encuentra la ronda 1

**Visto:** 2026-12-11, Gateway público de mainnet (v1.10.7).

`/state/entity/details` de XRD con `"at_ledger_state": {"epoch": E, "round": R}`, en la época
actual `E` = 365981:

| Ronda | Respuesta |
|---|---|
| 1 | 200 |
| 2, 5, 566, 583 | 400 `Epoch 365981 round R is beyond the end of the known ledger or invalid` |
| la ronda que el propio Gateway acababa de dar en `ledger_state` | 400, mismo mensaje |

Es decir, el Gateway rechaza un estado del ledger que él mismo acaba de informar.

**Causa (en el código):** la búsqueda pide la primera transacción de la ronda,
`IndexInRound == 0` (`DbQueryExtensions.cs:122`), pero la ingesta solo reinicia el contador al
empezar una época, no al empezar una ronda
(`LedgerTransactionProcessor.cs:184`: `data.NewEpochIndex.HasValue ? 0 : last.IndexInRound + 1`).
Solo la primera ronda de cada época tiene una transacción con índice 0.

**`radixd`:** responde la primera transacción de cualquier ronda (misma petición: 200 para las
rondas 1, 2 y la actual, cada una con su `state_version`).

## G2 · Gateway: `account_address: null` es un error del servidor

**Visto:** 2026-12-11, Gateway público de mainnet, `/state/account/page/resource-preferences`
y `/state/account/page/authorized-depositors`.

| Cuerpo | Respuesta |
|---|---|
| `{}` | 400 `Required property 'account_address' not found in JSON.` |
| `{"account_address": ""}` | 400 `'AccountAddress' must be a valid Bech32M-encoded RadixAddress.` |
| `{"account_address": null}` | **500** `UnknownException` |

Una petición mal formada es un error del cliente (400), como muestran las dos primeras filas;
el caso nulo se salta la validación y acaba en error interno.

**`radixd`:** 400 `InvalidRequestError` con el mensaje de propiedad ausente, igual que `{}`.

## G3 · Gateway: el paquete Package en `state_version` 1 es un error del servidor

**Visto:** 2026-12-10 y de nuevo 2026-12-11 (tres repeticiones), Gateway público de mainnet.

`/state/entity/details` y `/state/package/page/blueprints` de
`package_rdx1pkgxxxxxxxxxpackgexxxxxxxxx000726633226xxxxxxxxxpackge` con
`"at_ledger_state": {"state_version": 1}` responden **500** `UnknownException`. El mismo paquete
en las versiones 2, 100 y 1000 responde 200; otras entidades de génesis en la versión 1 (XRD, el
paquete Account, el faucet) responden 200. Una entidad que aún no existe recibe 404 en otras
partes del mismo Gateway, así que el 500 no es una respuesta prevista.

**Causa:** desconocida; no la hemos localizado en el código.

**`radixd`:** no imita el 500. Hoy responde 400 a esta petición porque el índice aún no sirve
lecturas históricas de entidades que han cambiado desde entonces; esa limitación es nuestra y
está en la hoja de ruta.

## G4 · Gateway: una dirección de cuenta de longitud errónea es un error del servidor

**Visto:** 2026-12-15, Gateway público de mainnet (v1.10.7), todas las rutas con un campo de
dirección (198 peticiones, 9 clases de dirección que pasan la validación pero no nombran nada).

| Dirección (Bech32m válida, sufijo `_rdx`) | Respuesta |
|---|---|
| HRP de otro tipo de entidad, sin tipo, o byte de entidad que no casa con el HRP | 404 `EntityNotFoundError` |
| la dirección de una cuenta real en mayúsculas | 404 `EntityNotFoundError` (se busca por el texto exacto) |
| `account_rdx…` con 29 o 31 bytes | **500** `UnknownException` en todas las rutas salvo las de *key-value store* |
| lo mismo en `/state/key-value-store/keys` y `/data` | 404 `EntityNotFoundError` |

En todos los demás casos una dirección que no nombra ninguna entidad es «no encontrada», así
que el 500 es la única respuesta que no encaja.

**Causa (en el código):** cuando una dirección no está en la base de datos, `EntityQuerier`
prueba si es una cuenta o identidad preasignada (`EntityQuerier.cs:217`, `address.Decode()`), y
`RadixAddressCodec.DecodeEntityAddress` lanza `AddressException` si los datos no miden 30 bytes
(`RadixAddressCodec.cs:80-82`). Nadie la captura. Las rutas de *key-value store* no pasan por
esa búsqueda y por eso responden 404.

**`radixd`:** 404 `EntityNotFoundError` con la dirección dada, como para cualquier otra
dirección que no nombra nada; en `/state/entity/details` la dirección se omite de `items`.

## G5 · Gateway: un JSON muy anidado es un error del servidor

**Visto:** 2026-12-16, Gateway de mainnet (v1.10.7), `/state/entity/page/fungibles` con una
propiedad desconocida `x` que lleva listas u objetos anidados (unas 40 peticiones).

| Cuerpo | Respuesta |
|---|---|
| `x` anidado 31 niveles | 200 (la propiedad desconocida se salta) |
| `x` anidado 32 niveles o más | **500** `UnknownException` |
| lo mismo, con `"limit_per_page":"q"` antes o después | 400: el error de `limit_per_page` **y** `The reader's MaxDepth of 32 has been exceeded. Path 'x[0]…[0]'` |
| lo mismo, sin `address` | 400: `Required property 'address' not found` y el error de MaxDepth |
| un error de sintaxis normal (`[1 2]`) dentro de `x` anidado 30 niveles (clave de 31 segmentos) | 400 |
| lo mismo anidado 31 niveles (clave de 32 segmentos), solo | **500** |
| `limit_per_page:"q"` más un error de sintaxis a 33 niveles, pasado el de MaxDepth | **500** |

O sea, el Gateway sabe qué está mal (lista el error de MaxDepth cuando responde 400), pero
responde con un error del servidor a una equivocación del cliente.

**Causa (deducida del `ModelStateDictionary` de ASP.NET Core y confirmada con las cinco
predicciones de las últimas filas de la tabla):** el Gateway lee los cuerpos con el formateador
Newtonsoft de ASP.NET Core, cuyo `MaxDepth` es 32. Cada error de lectura se guarda en
`ModelState` bajo su ruta, partida en cada `.` y `[`. Una clave de 32 segmentos se guarda, pero
no cuenta cuando `ModelState` decide si es válido; una clave de más segmentos hace que
`ModelState` lance una excepción. Con solo errores así, `ModelState` cuenta como válido aunque
no se construyó la petición, y el controlador falla (500); la excepción también es un 500. Con
cualquier otro error menos profundo, `ModelState` no es válido y el 400 lista todos los errores.

**`radixd`:** 400 `InvalidRequestError` con todos los errores, también el de MaxDepth, como hace
el Gateway cuando viene otro error con ellos. `MaxDepth` es 32, como en el Gateway.

## N1 · Nodo: `MemoryLeakDetector` falla con cualquier recolector que no sea G1

**Visto:** en un validador de Stokenet con 1 CPU, cada minuto.

Con una CPU (o poca memoria) la JVM elige el recolector serie, cuyo espacio de generación vieja
se llama `Tenured Gen`. `MemoryLeakDetector` (v1.4.0.0,
`core/src/main/java/com/radixdlt/utils/MemoryLeakDetector.java`) solo busca `"G1 Old Gen"`:
`getMemoryUsageBeforeGc().get(OLD_GEN_GC_NAME).getUsed()` recibe `null` y lanza un
`NullPointerException` en cada recolección, así que el detector nunca funciona y el registro se
llena de trazas.

**Fork:** busca el espacio de generación vieja de cualquier recolector (`G1 Old Gen`,
`Tenured Gen`, `PS Old Gen`, `ZGC Old Generation`), con prueba unitaria; commit `fcb7786e5b` de
la rama `radixd-f1` de nuestro fork de `babylon-node`. Funcionando en nuestros dos nodos de
prueba.

---

## Comprobado y no contado como fallo

- **`NotSyncedUpError` mientras la red está parada.** El Gateway rechaza lecturas cuando su
  última ronda tiene más de `ReadRequestAcceptableDbLedgerLagSeconds` (30 s por defecto)
  respecto al reloj. En mainnet la red pasa a veces 25–45 s sin confirmar (rondas que caducan),
  y un índice que está en la punta se rechaza. Es una decisión de diseño con umbral
  configurable, no un fallo (vimos una vez al Gateway público responder 200 con la punta de
  hace 30 s; su umbral configurado no es público).
  `radixd` mantiene la regla del reloj, pero responde cuando el índice tiene todo lo que tiene
  el nodo y el nodo va a la par de la red (medido: 17 rechazos falsos → 0 en 83 min).
- **Descriptores de fichero abiertos.** Un nodo de mainnet usaba 42 058 de los 65 536
  descriptores permitidos, 36 448 de ellos para ficheros SST de `transaction_receipts`. Es un
  riesgo de dimensionado del tamaño de fichero por defecto de RocksDB a medida que crece el
  ledger, no un fallo; está en nuestra hoja de ruta (SST más grandes).
- **`/core/stream/transactions` se niega sin el índice de ejecuciones locales.** Comportamiento
  documentado, no un fallo; `radixd` lee el ledger con su propio *stream*.
