# Fallos encontrados en el Gateway y el nodo oficiales

[English](OFFICIAL-ISSUES.md) · [Índice de la documentación](README.es.md)

Mientras construimos `radixd` lo comparamos, respuesta a respuesta, con el Babylon Gateway
oficial (C#, v1.10.7, el que sirve mainnet) y usamos el nodo oficial (`babylon-node`
v1.4.0.0). Esta página recoge los fallos de esos componentes oficiales que hemos encontrado y
qué hace `radixd` (o nuestro fork del nodo) en su lugar.

**Qué entra en la lista.** Solo fallos reproducidos contra el servicio oficial en vivo o con el
código oficial, cuya causa hemos localizado o cuya respuesta contradice las propias reglas de
la API oficial. Cuando no sabemos la causa, lo decimos. Lo que comprobamos y resultó *no* ser
un fallo está en la última sección, para que nadie lo vuelva a informar.

## Resumen

G: fallo del Gateway. N: fallo del nodo.

| # | Fallo, y qué hace `radixd` o el fork del nodo |
|---|---|
| [G1](#g1--gateway-at_ledger_state-por-época-y-ronda-no-encuentra-la-mayoría-de-las-rondas) | `at_ledger_state` por `epoch` + `round` rechaza rondas que existen: todas menos las primeras de la época<br>**`radixd`:** Responde cualquier ronda de su ventana de historial |
| [G2](#g2--gateway-account_address-null-es-un-error-del-servidor) | `account_address: null` da 500 en vez de 400<br>**`radixd`:** 400 `'Account Address' must not be empty.` |
| [G3](#g3--gateway-el-paquete-package-en-state_version-1-es-un-error-del-servidor) | El paquete Package en `state_version` 1 da 500<br>**`radixd`:** No se imita (ver entrada) |
| [G4](#g4--gateway-una-dirección-de-cuenta-de-longitud-errónea-es-un-error-del-servidor) | Una dirección `account_` cuyos datos no miden 30 bytes da 500 (según el código, también una `identity_`)<br>**`radixd`:** 404 `EntityNotFoundError`, como cualquier dirección que no nombra nada |
| [G5](#g5--gateway-un-json-muy-anidado-es-un-error-del-servidor) | Un JSON anidado 32 niveles (o un error a esa profundidad) da 500 salvo que venga otro error menos profundo<br>**`radixd`:** 400 con todos los errores |
| [G6](#g6--gateway-el-total_count-de-un-almacén-clave-valor-sale-mal-tras-una-transacción-que-escribe-varias-claves) | El `total_count` de `/state/key-value-store/keys` sale mal (de más o de menos) en los almacenes donde una transacción escribió varias claves<br>**`radixd`:** El número de claves que dan las páginas |
| [G7](#g7--gateway-el-error-de-una-transacción-rechazada-lleva-el-mensaje-como-type) | El error de una transacción rechazada lleva el mensaje donde va su `type`<br>**`radixd`:** `InvalidTransactionError`, como define la API |
| [G8](#g8--gateway-una-transacción-de-dos-bytes-es-un-error-del-servidor) | `/transaction/submit` con menos de 3 bytes da 500<br>**`radixd`:** 400, como con un prefijo desconocido |
| [G9](#g9--gateway-prevalidar-un-depósito-de-un-recurso-desconocido-es-un-error-del-servidor) | `/transaction/account-deposit-pre-validation` con un recurso o una insignia que no está en el ledger da 500<br>**`radixd`:** 404 `EntityNotFoundError`, con la dirección |
| [G10](#g10--gateway-un-requisito-de-rol-pedido-dos-veces-repite-sus-entidades) | `/extensions/entities-by-role-requirement/lookup` con el mismo requisito dos veces repite cada entidad, deja fuera otras y no da `next_cursor`<br>**`radixd`:** Cada requisito se responde como si se pidiera solo |
| [G11](#g11--gateway-un-limit_per_page-negativo-es-un-error-del-servidor-en-los-requisitos-de-rol) | `/extensions/entities-by-role-requirement/page` con `limit_per_page` por debajo de -1 da 500<br>**`radixd`:** 200 con una página vacía, como da el Gateway con -1 |
| [G12](#g12--gateway-un-cursor-de-titulares-cuya-cantidad-no-es-un-número-es-un-error-del-servidor) | `/extensions/resource-holders/page` con un cursor cuya cantidad no es un número da 500<br>**`radixd`:** 400, en `Cursor` |
| [G13](#g13--gateway-un-id-entre-corchetes-de-un-requisito-implícito-no-se-resuelve) | `/extensions/implicit-requirements/lookup` no resuelve ningún id escrito entre corchetes, como se escribe en el resto de sitios un id de bytes<br>**`radixd`:** Se resuelve, con corchetes o sin ellos |
| [G14](#g14--gateway-un-id-nulo-de-la-insignia-de-ejecución-del-sistema-es-un-error-del-servidor) | `/extensions/implicit-requirements/lookup` con `non_fungible_id: null` del recurso de ejecución del sistema da 500<br>**`radixd`:** 200 sin `resolved`, como da el Gateway con los otros cuatro recursos |
| [N1](#n1--nodo-memoryleakdetector-falla-con-cualquier-recolector-que-no-sea-g1) | `MemoryLeakDetector` lanza `NullPointerException` en cada recolección con cualquier recolector que no sea G1<br>**Fork:** Corregido en el fork del nodo |

---

## G1 · Gateway: `at_ledger_state` por época y ronda no encuentra la mayoría de las rondas

**Visto:** 2026-12-11 y 2026-12-26, Gateway público de mainnet (v1.10.7 en la primera fecha).

`/state/entity/details` de XRD con `"at_ledger_state": {"epoch": E, "round": R}`, en la época
actual `E` = 365981:

| Ronda | Respuesta |
|---|---|
| 1 | 200 |
| 2, 5, 566, 583 | 400 `Epoch 365981 round R is beyond the end of the known ledger or invalid` |
| la ronda que el propio Gateway acababa de dar en `ledger_state` | 400, mismo mensaje |

Es decir, el Gateway rechaza un estado del ledger que él mismo acaba de informar.

En otras épocas encuentra algunas rondas posteriores a la primera, y no son las mismas en todas
(2026-12-26). En la época 370000 responde las rondas 1 y 2 y rechaza la 3, la 4 y la 5, que
existen: si se piden por `state_version` (579766111, 579766112 y 579766113), el propio Gateway las nombra.
En las épocas 40000, 100000 y 200000 responde las rondas 1 a 5 y la 10; en la 300000, de esas,
solo la 1.

**Causa (en el código):** la búsqueda pide la primera transacción de la ronda,
`IndexInRound == 0` (`DbQueryExtensions.cs:122`), pero la ingesta solo reinicia el contador
donde ve una época nueva, no al empezar una ronda
(`LedgerTransactionProcessor.cs:184`: `data.NewEpochIndex.HasValue ? 0 : last.IndexInRound + 1`).
Ve una época nueva en cada ronda cuya época no es la de la última transacción del *lote anterior*
(línea 137). Por eso las rondas con índice 0 son la primera de la época y las siguientes que se
leyeron en el mismo lote: cuántas, depende de cómo leyó el Gateway el ledger.

**`radixd`:** responde la primera transacción de cualquier ronda dentro del historial que guarda
su índice (las últimas 8 000 000 de versiones; una ronda más antigua recibe un 400). La misma petición da 200 para las
rondas 1, 2 y la actual, cada una con su `state_version`.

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

`/transaction/account-deposit-pre-validation` hace lo mismo (visto el 26-12-2026), y también con un
`resource_address` nulo en su `badge`.

**`radixd`:** 400 `'Account Address' must not be empty.` (`'Resource Address' must not be empty.`
para la insignia), que es lo que responde el Gateway público de Stokenet en esa ruta.

## G3 · Gateway: el paquete Package en `state_version` 1 es un error del servidor

**Visto:** 2026-12-10 y de nuevo 2026-12-11 (tres repeticiones), Gateway público de mainnet.

`/state/entity/details` y `/state/package/page/blueprints` de
`package_rdx1pkgxxxxxxxxxpackgexxxxxxxxx000726633226xxxxxxxxxpackge` con
`"at_ledger_state": {"state_version": 1}` responden **500** `UnknownException`. El mismo paquete
en las versiones 2, 100 y 1000 responde 200; otras entidades de génesis en la versión 1 (XRD, el
paquete Account, el faucet) responden 200. Una entidad que aún no existe recibe 404 en otras
partes del mismo Gateway, así que el 500 no es una respuesta prevista.

**Causa:** desconocida; no la hemos localizado en el código.

**`radixd`:** no imita el 500. Responde 400, porque la versión 1 es anterior al historial
que guarda su índice ([F2 §2](phases/F2.es.md#2-qué-se-ha-hecho)). Ese límite es nuestro.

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
el Gateway cuando la petición tiene además otro error. `MaxDepth` es 32, como en el Gateway.

## G6 · Gateway: el `total_count` de un almacén clave-valor sale mal tras una transacción que escribe varias claves

**Visto:** 2026-12-18, Gateway de mainnet (v1.10.7), `/state/key-value-store/keys` en los 20
almacenes de nuestras grabaciones de mainnet cuyo `total_count` no coincidía con el de `radixd`,
cada uno en una `state_version` fija. Recorrimos todas las páginas en los dos.

| Almacén (final de la dirección) | Claves en las páginas (Gateway = `radixd`) | `total_count` del Gateway | `total_count` de `radixd` |
|---|---:|---:|---:|
| `…v29ftm63mhs0` (sus 11 claves escritas por última vez en una sola transacción) | 11 | **1** | 11 |
| `…kh9amytl05pl` | 151 | **7** | 151 |
| `…e83secxzpc05` | 146 | **49** | 146 |
| `…rmys0ylx3myh` | 882 | **879** | 882 |
| `…4ua75790dgfl` | 4 | **5** | 4 |

En los 20 almacenes los dos dan las mismas claves, en el mismo orden y con las mismas versiones;
solo falla el `total_count` del Gateway, por exceso o por defecto. Los 20 tienen transacciones que
escribieron más de una de sus claves (hasta 69 en una transacción). En los otros 20 almacenes
grabados las cuentas coinciden.

**Causa (seguida en el código, `c4ac0e5f8`):** `KeyValueStoreProcessor.ProcessChanges` añade una
fila de `key_value_store_totals_history` **por cada clave cambiada**; una transacción que escribe N
claves de un almacén añade N filas con la misma `from_state_version` y las cuentas parciales 1…N.
Los dos lectores toman la fila más nueva con `ORDER BY from_state_version DESC LIMIT 1` y sin
desempate: la consulta de la API (`KeyValueStoreQueries.cs`) y el propio cargador del ingestor
(`ExistingKeyValueStoreTotalsHistory`). Postgres puede devolver cualquiera de las N: la API da
entonces una cuenta parcial y, si esa transacción cierra un lote de ingesta, el lote siguiente
continúa desde la cuenta parcial y los totales guardados quedan mal desde ahí (así puede salir
también una cuenta de más). `EntityMetadataProcessor` lo hace bien: una fila de totales por
entidad y versión.

**Arreglo:** escribir una fila de totales por (almacén, versión), como el procesador de metadata;
añadir `, id DESC` a los dos `ORDER BY`; recalcular una vez los totales guardados a partir de
`key_value_store_entry_history`.

**`radixd`:** `total_count` es el número de claves que tiene el almacén en esa versión
(comprobado recorriendo todas las páginas de los 20 almacenes).

## G7 · Gateway: el error de una transacción rechazada lleva el mensaje como `type`

**Visto:** 25-12-2026, Gateway público de mainnet (v1.10.7), `/transaction/submit` con 16
transacciones que ninguna red puede aceptar (épocas pasadas o futuras, otra red, firma errónea,
bytes cortados…).

Las 16 respuestas llevan el mensaje dos veces, la segunda donde va la clase de error:

```json
{"message": "Expected notarized transaction", "code": 400,
 "details": {"type": "Expected notarized transaction"}}
```

La definición de la API enumera los valores de `details.type`, y el de este error es
`InvalidTransactionError`; un cliente que lea la respuesta por ese campo encuentra un tipo que no
existe. El Gateway público de Stokenet responde a las mismas transacciones con
`InvalidTransactionError`.

**Causa (en el código):** `InvalidTransactionException.cs` crea el error con
`new InvalidTransactionError(userFacingMessage)`, pero el único parámetro de ese constructor es
`type`.

**Arreglo:** `new InvalidTransactionError()`.

**`radixd`:** `InvalidTransactionError`, con el `message` del Gateway palabra por palabra.

## G8 · Gateway: una transacción de dos bytes es un error del servidor

**Visto:** 25-12-2026, Gateway público de mainnet (v1.10.7), `/transaction/submit`.

| `notarized_transaction_hex` | Respuesta |
|---|---|
| `4d2203` | 400 `Expected notarized transaction` |
| `4d22` | **500** `UnknownException` |

**Causa (en el código):** `SubmissionService.cs` lee `notarizedTransactionBytes[2]` sin mirar antes
la longitud.

**Arreglo:** rechazar menos de tres bytes igual que un prefijo desconocido.

**`radixd`:** 400 `Invalid transaction: Unable to decode transaction. Unexpected payload prefix.`,
que es lo que responde el Gateway público de Stokenet.

## G9 · Gateway: prevalidar un depósito de un recurso desconocido es un error del servidor

**Visto:** 26-12-2026, Gateway público de mainnet (v1.10.7),
`/transaction/account-deposit-pre-validation` con una cuenta que está en el ledger.

| Petición | Respuesta |
|---|---|
| `resource_addresses` con una dirección bien formada que no está en el ledger | **500** `UnknownException` |
| la misma dirección como recurso de la insignia (`badge`) | **500** `UnknownException` |

**Causa (en el código):** `DepositPreValidationQuerier.cs` resuelve las direcciones con
`ResolveEntityIds`, que deja fuera las desconocidas, y después lee cada una del diccionario por su
dirección.

**Arreglo:** rechazar la dirección que no se ha encontrado.

**`radixd`:** 404 `EntityNotFoundError` con la dirección. (El Gateway público de Stokenet la rechaza
con un 400.)

## G10 · Gateway: un requisito de rol pedido dos veces repite sus entidades

**Visto:** 26-12-2026, Gateway público de mainnet (v1.10.7),
`/extensions/entities-by-role-requirement/lookup`, que da las 20 primeras entidades de cada
requisito. Con XRD, que piden 60 entidades:

| `requirements` | `total_count` | Entidades dadas | Distintas | `next_cursor` |
|---|---|---|---|---|
| XRD una vez | 60 | 20 | 20 | sí |
| XRD dos veces | 60 (en los dos elementos) | 20 | **10**, cada una dos veces | **no hay** |

Un cliente que lee la segunda respuesta no ve cursor y da la lista por completa, con 10 de las 60
entidades.

**Causa (en el código):** `EntitiesByRoleRequirementQuerier.cs` cruza las filas encontradas con la
lista de requisitos tal como llegó, así que cada fila sale una vez por cada vez que está su
requisito, y después las agrupa por requisito. El grupo tiene el doble de filas: las 20 primeras
son 10 entidades, y la comprobación de que hay otra página (`Count == limit + 1`) ya no se cumple.

**Arreglo:** consultar una sola vez cada requisito distinto.

**`radixd`:** responde a cada requisito como si se pidiera solo, esté las veces que esté.

## G11 · Gateway: un `limit_per_page` negativo es un error del servidor en los requisitos de rol

**Visto:** 26-12-2026, Gateway público de mainnet (v1.10.7),
`/extensions/entities-by-role-requirement/page`.

| `limit_per_page` | Respuesta |
|---|---|
| 0 | 200, sin entidades, con el `total_count` y un `next_cursor` |
| -1 | 200, sin entidades, `total_count` 0 |
| -2, -5 | **500** `UnknownException` |

**Causa (en el código):** el validador de esta petición no comprueba el límite, como sí hacen los
de otras páginas, y la consulta pide `limit + 1` filas: un `LIMIT` negativo, que Postgres rechaza.

**Arreglo:** comprobar el límite como las demás páginas.

**`radixd`:** 200 con una página vacía y `total_count` 0 para cualquier límite negativo, como da el
Gateway con -1.

## G12 · Gateway: un cursor de titulares cuya cantidad no es un número es un error del servidor

**Visto:** 26-12-2026, Gateway público de mainnet (v1.10.7), `/extensions/resource-holders/page`. El
cursor es JSON en Base64, y su `b` es la cantidad por la que empieza la página:

| `b` del cursor | Respuesta |
|---|---|
| `"3000000000000000000"`, `"3e18"`, `"-5"`, `"NaN"` | 200 |
| `""`, `"0x10"`, `"3_000"`, `"Infinity"`, `"-Infinity"`, `true` | **500** `UnknownException` |
| un número de 1100 cifras | **500** `UnknownException` |

**Causa (en el código):** `ResourceHoldersQuerier.cs` pasa `b` a la consulta tal como llegó, y la
consulta lo convierte en número: `Cast(@balanceBoundary AS numeric(1000,0))`. Postgres rechaza un
texto que no es un número, un infinito y un número de más de 1000 cifras.

**Arreglo:** comprobar antes de la consulta que `b` es un número de 1000 cifras como máximo, y
responder 400 si no lo es.

**`radixd`:** 400 `'Cursor' holds no number under 'b'.` con lo que no es un número. Uno mayor que
cualquier cantidad empieza en el primer titular, como los más cortos en el Gateway.

## G13 · Gateway: un id entre corchetes de un requisito implícito no se resuelve

**Visto:** 26-12-2026, Gateway público de mainnet (v1.10.7). La misma insignia del recurso
*global caller*, cuyo hash es `2717d433a563f48654be0dfe3f050a7ad9473c4843c2ebca27f51b64aa079b15`,
pedida en dos rutas:

| `non_fungible_id` | `/extensions/implicit-requirements/lookup` | `/extensions/entities-by-role-requirement/lookup` |
|---|---|---|
| `[2717d433…9b15]` | 200 **sin `resolved`** | 2 entidades |
| `2717d433…9b15` | 200, resuelta a su componente | 0 entidades |

Un id de bytes se escribe entre corchetes, y así lo da el propio Gateway en las reglas de acceso de
una entidad. Llevado de ahí a esta ruta, que existe para explicar esas reglas, se responde como una
insignia que no corresponde a nada conocido, sin ningún error que avise del problema.

**Causa (en el código):** `ImplicitRequirementsProcessor.cs` guarda el hash en hexadecimal sin más
(`ToHex()`), y `ImplicitRequirementsQuerier.cs` lo compara con el texto de la petición tal como
llegó (`ir.hash = variables.hash`).

**Arreglo:** quitar los corchetes del id antes de la consulta.

**`radixd`:** resuelve las dos formas.

## G14 · Gateway: un id nulo de la insignia de ejecución del sistema es un error del servidor

**Visto:** 26-12-2026, Gateway público de mainnet (v1.10.7), `/extensions/implicit-requirements/lookup`
con un requisito cuyo `non_fungible_id` es `null`:

| `resource_address` | Respuesta |
|---|---|
| el recurso de ejecución del sistema | **500** `UnknownException` |
| el recurso *global caller* | 200 sin `resolved` |

**Causa (en el código):** el validador deja pasar un id nulo. `ImplicitRequirementsQuerier.cs`
guarda las insignias del sistema en un diccionario por su id (`TryAdd(item.NonFungibleId, …)`), y un
diccionario de .NET no admite una clave nula. Los otros recursos van por una clave que lleva también
el tipo de recurso, y que nunca es nula.

**Arreglo:** rechazar un id nulo con un 400 en el validador, o responderlo sin `resolved` también
aquí.

**`radixd`:** 200 sin `resolved`, con los cinco recursos.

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
  el nodo, el nodo va a la par de la red y su última ronda tiene como mucho cinco minutos
  (medido: 17 rechazos falsos → 0 en 83 min).
- **Descriptores de fichero abiertos.** Un nodo de mainnet usaba 42 058 de los 65 536
  descriptores permitidos, 36 448 de ellos para ficheros SST de `transaction_receipts`. Es un
  riesgo de dimensionado del tamaño de fichero por defecto de RocksDB a medida que crece el
  ledger, no un fallo.
- **`/core/stream/transactions` se niega sin el índice de ejecuciones locales.** Comportamiento
  documentado, no un fallo; `radixd` lee el ledger con su propio *stream*.
