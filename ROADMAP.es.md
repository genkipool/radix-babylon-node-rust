# Hoja de ruta

[English](ROADMAP.md) · [README](README.es.md) · [Documentación](docs/README.es.md)

Para quien quiera saber qué funciona hoy, qué viene después y cómo se sabe que está terminado.

Estado a 2026-12-28. Las fases van en este orden; no hay fechas. Todavía no se ha publicado ninguna
versión, y lo previsto puede cambiar al medirlo.

## Adónde va

Hoy una billetera, una dApp o un explorador necesita el Babylon Gateway: un servicio aparte, con una
base de datos PostgreSQL, en una dirección de la que dependen todos. Este proyecto pone dentro del
nodo lo que necesitan, en dos bloques:

- **Bloque A: sin Gateway.** `radixd`, el programa de este proyecto, ejecuta el nodo Java de Babylon
  como proceso hijo. Añade un índice para buscar en el ledger, una API como la del Gateway, la
  historia en ficheros y conexiones con el nodo sin abrir puertos. El índice y la API necesitan el pequeño
  [fork](docs/ARCHITECTURE.es.md#el-fork-del-nodo-java) del nodo que hace este proyecto; con el
  oficial, `radixd` solo lo instala, lo vigila y lo actualiza.
- **Bloque B: sin Java.** El nodo Java se sustituye pieza a pieza por Rust, dentro del mismo binario.
  Las órdenes, la configuración y los datos del operador siguen igual.

Al final habrá dos descargas para elegir: con Java y enteramente en Rust.

## Qué funciona hoy

- Instalar, actualizar, vigilar y comprobar un nodo con un solo programa
  ([F1](docs/phases/F1.es.md)).
- Un índice del ledger: saldos, NFT, metadatos y totales, listos para buscar en ellos y comprobados
  con los hashes del propio ledger ([F2](docs/phases/F2.es.md)).
- Las 36 rutas del Gateway, de lectura y de envío: una app cambia solo su URL
  ([F3](docs/phases/F3.es.md)).
- Abrir esa API a otras máquinas, con un reparto del trabajo entre clientes
  ([guía](docs/guides/open-the-api.es.md)).
- Un servidor MCP, para que un agente de IA cuide del nodo.

Es experimental y no se ha auditado: todavía no es para validadores.

## Las fases de un vistazo

✅ hecha · 🔄 en curso · ⏳ sin empezar

| Fase | Bloque | Qué es |
|---|---|---|
| ✅&nbsp;F0 | A | **Mediciones de partida.** Cuánto gasta el nodo Java y qué contesta el Gateway, grabado para comparar después. |
| ✅&nbsp;[F1](docs/phases/F1.es.md) | A | **Un programa que lleva el nodo.** `radixd` instala, configura, vigila y actualiza el nodo Java. |
| ✅&nbsp;[F2](docs/phases/F2.es.md) | A | **Un índice para buscar en el ledger.** Una base de datos dentro de `radixd` con los saldos, los NFT, los metadatos y los totales de cada token. |
| 🔄&nbsp;[F3](docs/phases/F3.es.md) | A | **Una API como la del Gateway.** Billeteras, dApps y exploradores leen saldos y envían transacciones a través de `radixd`. |
| 🔄&nbsp;[F4](#f4-toda-la-historia-en-ficheros) | A | **Toda la historia, en ficheros.** Las transacciones antiguas se guardan fuera del nodo, en ficheros que cualquiera puede comprobar y consultar. |
| ⏳&nbsp;[F5](#f5-nodos-accesibles-sin-puertos-abiertos) | A | **Nodos accesibles sin puertos abiertos.** Una billetera o una app llega a un nodo aunque esté detrás de un router doméstico. |
| ⏳&nbsp;[F6](#f6-billeteras-y-apps-sin-una-dirección-central) | A | **Billeteras y apps sin una dirección central.** Los programas que usa la gente aprenden a trabajar con varios nodos. |
| ⏳&nbsp;[F7](#bloque-a-sin-gateway) | A | **Nadie necesita el Gateway.** Billeteras y apps funcionan 30 días sin llamarlo, y el nodo gasta menos memoria y disco. |
| ⏳&nbsp;[F8](#bloque-b-el-nodo-en-rust) | B | **Un banco de pruebas para comparar.** Los mismos escenarios y los mismos fallos, contra el nodo Java y contra el código en Rust. |
| ⏳&nbsp;[F9](#bloque-b-el-nodo-en-rust) | B | **Las primeras piezas en Rust.** Las que no hablan con otros nodos, como las reglas que impiden a un validador votar dos veces. |
| ⏳&nbsp;[F10](#bloque-b-el-nodo-en-rust) | B | **Sincronizar el ledger con Rust.** Pedir a otros nodos las transacciones que faltan, hasta estar al día. |
| ⏳&nbsp;[F11](#bloque-b-el-nodo-en-rust) | B | **Hablar con otros nodos desde Rust.** Las conexiones y los mensajes de la red de Radix, iguales byte a byte. |
| ⏳&nbsp;[F12](#bloque-b-el-nodo-en-rust) | B | **El consenso en Rust.** El acuerdo entre validadores, por votos, sobre qué transacciones se confirman y en qué orden. |
| ⏳&nbsp;[F13](#bloque-b-el-nodo-en-rust) | B | **Un nodo sin Java.** El nodo entero en un solo programa en Rust, que gasta menos memoria. |
| ⏳&nbsp;[F14](#bloque-b-el-nodo-en-rust) | B | **Otra forma de conectar los nodos.** Los nodos Rust hablarán entre sí también por iroh, la conexión cifrada de F5, sin abrir puertos. |

Qué se construyó de F1 a F3, cómo se probó y sus límites están en sus páginas. Qué cambia al
actualizar `radixd`, en el [registro de cambios](CHANGELOG.es.md).

## Bloque A: sin Gateway

Fases F0 a F7. Al acabarlas, ninguna billetera ni app necesita el Gateway. De F3 a F6 hay más detalle
debajo de la tabla.

| Fase | Qué se hace |
|---|---|
| **F0**<br>Mediciones de partida | Se mide cuánta memoria, disco y tiempo usa el nodo Java, y se graban peticiones reales al Gateway con sus respuestas, en mainnet (la red real) y en Stokenet (la red de pruebas de Radix).<br>**Antes:** nadie puede demostrar si un cambio mejora o empeora.<br>**Después:** cada cambio se compara con cifras y respuestas reales. |
| **[F1](docs/phases/F1.es.md)**<br>Un programa que lleva el nodo | Se crea `radixd`: un programa y un fichero de configuración. Descarga y comprueba el nodo Java, lo configura, lo arranca, vigila su salud y lo reinicia si falla. También lo actualiza, crea y comprueba copias del ledger (*snapshots*) y se hace cargo de un nodo que ya existe sin perder sus claves ni sus datos.<br>**Antes:** el nodo Java se instala, se vigila y se actualiza con herramientas aparte.<br>**Después:** lo hace un solo programa, que vuelve a la versión anterior si una actualización falla. |
| **[F2](docs/phases/F2.es.md)**<br>Un índice para buscar en el ledger | `radixd` lee del nodo cada transacción confirmada, la comprueba y apunta lo que cambia en una base de datos propia, el índice: saldos, NFT, metadatos y cuánto hay de cada token. Un nodo que ya funciona, con el fork de este proyecto, llena el índice con su estado actual, sin repetir toda la historia.<br>**Antes:** saber todo lo que tiene una cuenta exige el Gateway y su PostgreSQL.<br>**Después:** lo sabe `radixd`, en la misma máquina que el nodo. |
| **[F3](docs/phases/F3.es.md)**<br>Una API como la del Gateway | `radixd` contesta a las 36 rutas del Gateway con el mismo formato: leer cuentas y tokens, simular una transacción, enviarla y seguirla hasta que se confirma. Se compara con las respuestas grabadas en F0. El operador puede abrir esta API a otras máquinas, con límites para que un cliente no deje sin servicio a los demás.<br>**Antes:** el índice existe, pero las apps no saben preguntarle.<br>**Después:** una app lo usa cambiando solo la URL. |
| **[F4](#f4-toda-la-historia-en-ficheros)**<br>Toda la historia, en ficheros | Se copia toda la historia del ledger a ficheros que llevan las firmas de los validadores, y a tablas en las que se puede buscar. Los ficheros se suben solos a donde elija el operador, y `radixd` contesta con ellos lo que el nodo ya ha borrado. También llegan un menú en la terminal, abrir o cerrar la API en un paso y la documentación de la API.<br>**Antes:** un nodo no puede dar la historia que borró para ahorrar disco.<br>**Después:** la da a partir de los ficheros, y ahorra el disco. |
| **[F5](#f5-nodos-accesibles-sin-puertos-abiertos)**<br>Nodos accesibles sin puertos abiertos | Billeteras y apps se conectan al nodo con iroh, una conexión cifrada que atraviesa los routers domésticos. Se construye la forma de encontrar nodos y de cambiar a otro cuando uno falla, y los nodos se reparten la historia. El operador aprueba las acciones peligrosas desde su billetera, y un validador puede tener un segundo servidor que toma el relevo.<br>**Antes:** para usar un nodo desde fuera hay que abrir puertos y tener un dominio y un certificado.<br>**Después:** no hace falta nada de eso, y se encuentra otro nodo cuando uno falla. |
| **[F6](#f6-billeteras-y-apps-sin-una-dirección-central)**<br>Billeteras y apps sin una dirección central | Se cambian los programas que usa la gente para que trabajen con varios nodos: las billeteras de Android e iOS, el conector del navegador, las herramientas para hacer dApps y la web `radix-community`. Los cambios se ofrecen a quienes mantienen cada programa.<br>**Antes:** todos dependen de la dirección del Gateway: si falla, dejan de funcionar.<br>**Después:** cada uno tiene una lista de nodos y cambia de uno a otro solo. |
| **F7**<br>Nadie necesita el Gateway | El nodo aprende a contestar por sí mismo lo esencial, así que el índice pasa a ser opcional. Los validadores dejan de gastar en datos que solo necesita una API, y el disco tiene un límite: la historia se borra solo cuando ya está exportada.<br>**Antes:** billeteras y apps aún pueden acudir al Gateway para lo que un nodo no les dé.<br>**Después:** ninguna billetera ni app lo necesita.<br>**Terminada cuando** todo lo de F6 funciona 30 días sin una sola llamada al Gateway, y un nodo de mainnet pasa siete días dentro de la memoria y el disco de [las metas](#metas-y-cómo-van). |

### F3: lo que falta

Una billetera y una dApp reales con `radixd` en mainnet. En Stokenet está hecho. El resto, en
[su página](docs/phases/F3.es.md#6-lo-que-falta-de-f3).

### F4: toda la historia, en ficheros

Un nodo puede borrar historia antigua para ahorrar disco. Con esta fase, esa historia se guarda antes
en ficheros que cualquiera puede comprobar y consultar, donde elija cada operador.

- **Exportación** del ledger en segmentos con las firmas de los validadores. Dos nodos escriben el
  mismo segmento, byte a byte.
- **Tablas Parquet** de transacciones, eventos, saldos, metadatos y validadores, con índices para
  buscar por cuenta o por recurso.
- **Las firmas de los validadores, comprobadas** antes de que nada entre en el índice: hoy solo se
  comprueba con los hashes del ledger.
- **Subida automática** a una carpeta, un servidor web, S3, archive.org o Hugging Face.
- **Respuestas antiguas sacadas de esos ficheros** cuando el nodo ya las ha borrado, como el tiempo
  activo de un validador.
- **Un menú en la terminal**, al ejecutar `radix-cli` a solas, una página de manual y más órdenes
  disponibles para los agentes de IA.
- **La API, abierta a otras máquinas o cerrada en un paso**, sin reiniciar el nodo.
- **Documentación de la API** para quien haga una app.

**Terminada cuando** la historia de Stokenet y una parte de la de mainnet están publicadas en este
formato, una API contesta con ellas y la lista de validadores de una web real funciona con un nodo que
solo guarda historia reciente.

### F5: nodos accesibles sin puertos abiertos

Las conexiones usan [iroh](https://www.iroh.computer): cifradas, directas entre dos máquinas aunque
estén detrás de un router doméstico, y por un relé cuando no hay otro camino.

- **Leer un nodo desde cualquier sitio**, sin certificado, dominio ni puertos abiertos.
- **Encontrar nodos automáticamente**, y pasar a otro cuando uno falla.
- **Historia repartida entre nodos**, en vez de descargada de un servidor.
- **Nodos que se conectan entre sí sin abrir puertos**, y un nodo nuevo que arranca con copias que le
  dan otros, si al probarlo funciona bien.
- **Relés de los propios operadores**, también para que la billetera conecte con las dApps.
- **Acciones peligrosas aprobadas en la Radix Wallet del operador**, también cuando las pide un
  agente de IA desde otro equipo.
- **Dos servidores para un validador:** el segundo toma el relevo solo, y nunca firman los dos a la
  vez.
- **Límites para la Core API**, la API interna del nodo Java que lee `radixd`, cuando se abre a la red
  local.
- **Apps que esperan transacciones nuevas** en vez de preguntar una y otra vez: el nodo contesta
  cuando hay alguna, si al medirlo resulta mejor.

**Terminada cuando** una billetera y una app leen de un nodo detrás de un router sin nada abierto, una
billetera firma en una dApp solo con el relé de un operador, y las dos siguen al apagar ese nodo.

### F6: billeteras y apps sin una dirección central

Aquí el trabajo está en los programas que usa la gente: las billeteras de Android e iOS, el conector
del navegador, el dApp toolkit, la comprobación del inicio de sesión (ROLA), el SDK de Rust y la web
`radix-community`. La meta es que cada uno tenga una lista de nodos, encuentre otros y cambie de uno a otro solo.

La mayoría de estos programas no son de este proyecto: los cambios se ofrecerán a quienes los
mantienen. Si no los aceptan, habrá versiones aparte, marcadas como no oficiales.

**Terminada cuando** saldos, NFT, staking, historial, envíos e inicio de sesión funcionan en Stokenet y
en mainnet con el Gateway bloqueado, y siguen al apagar el nodo en uso.

## Bloque B: el nodo en Rust

Se busca gastar menos memoria y tener un solo programa que cuidar en vez de dos. El protocolo no
cambia.

Un fallo en el consenso puede parar un nodo o separarlo de la red. Por eso cada pieza se compara
primero con el nodo Java, y un nodo completo va siempre antes que un validador. Un nodo completo solo
sigue el ledger y no vota, así que puede funcionar pronto en mainnet; un validador vota primero en una
red privada, y solo después en Stokenet. No está previsto votar en mainnet.

Fases F8 a F14:

| Fase | Qué se hace |
|---|---|
| **F8**<br>Un banco de pruebas para comparar | Se construye un simulador de red que repite siempre los mismos fallos, se graban mensajes de nodos Java reales y se prepara el nodo para que el código en Rust calcule lo mismo que Java a su lado, solo para comparar: el nodo sigue usando el resultado de Java.<br>**Antes:** no se puede demostrar que el código en Rust hace lo mismo que Java.<br>**Después:** cada diferencia se ve antes de llegar a una red real.<br>**Terminada cuando** los mismos escenarios se ejecutan contra los dos. |
| **F9**<br>Las primeras piezas en Rust | Se escriben en Rust cuatro partes del nodo que no hablan con otros nodos: dónde se guardan los bloques propuestos, las reglas que impiden votar dos veces, el reenvío de las transacciones pendientes y la configuración. El nodo Java las usa, y cada una se compara con la suya.<br>**Antes:** esas partes solo existen en Java.<br>**Después:** el nodo Java funciona con las de Rust, que dan el mismo resultado.<br>**Terminada cuando** cada una da lo mismo que su versión en Java. Si las reglas de voto fallan alguna vez una comprobación, el nodo deja de votar. |
| **F10**<br>Sincronizar el ledger con Rust | Se escribe en Rust la parte que pide a otros nodos las transacciones que faltan y las comprueba, hasta que el nodo está al día. Se prueba con Stokenet entera y se compara la velocidad con la de Java.<br>**Antes:** Java pide las transacciones que faltan.<br>**Después:** lo hace Rust, desde cero o desde un snapshot.<br>**Terminada cuando** un nodo sincroniza Stokenet desde cero y desde un snapshot, con su velocidad comparada con la de Java. |
| **F11**<br>Hablar con otros nodos desde Rust | Se escribe en Rust cómo encuentra un nodo a los demás, cómo abre con ellos una conexión cifrada y cómo escribe y lee sus mensajes, iguales byte a byte a los de Java. Se prueba con nodos Java reales y con mensajes mal formados.<br>**Antes:** solo Java sabe hablar con los demás nodos.<br>**Después:** Rust también, y los nodos Java no notan la diferencia.<br>**Terminada cuando** coincide con los mensajes grabados en F8, habla con nodos Java reales y aguanta mensajes mal formados. |
| **F12**<br>El consenso en Rust | Se escribe en Rust el consenso: cómo los validadores acuerdan, por votos, qué transacciones se confirman y en qué orden. Primero solo calcula los votos y se comparan con los de Java durante semanas; después sigue mainnet sin votar; después vota en una red privada y en Stokenet.<br>**Antes:** solo Java calcula y firma los votos.<br>**Después:** Rust sigue mainnet sin votar, y vota en una red privada y en Stokenet.<br>**Terminada cuando** el estado del ledger es el mismo que con Java en cada versión. |
| **F13**<br>Un nodo sin Java | Cuando ningún trabajo pasa ya por Java, se quita Java y queda un solo programa. Se ajusta la memoria y se prueba siete días seguidos en Stokenet y en mainnet. La descarga con Java sigue disponible.<br>**Antes:** hay dos programas en marcha, Java y Rust.<br>**Después:** hay uno, y un nodo completo con su índice cabe en 4 GB de memoria.<br>**Terminada cuando** ningún trabajo ha pasado a Java durante 30 días, y un nodo completo con su índice pasa esos siete días en 4 GB. |
| **F14**<br>Otra forma de conectar los nodos | Los nodos Rust podrán usar también entre ellos iroh, la conexión cifrada de F5. Si el otro nodo no la conoce, siguen con la conexión TCP de hoy.<br>**Antes:** la TCP es el único camino entre nodos: si falla, no hay otro.<br>**Después:** hay dos, uno de ellos sin abrir puertos, y la TCP se mantiene siempre.<br>**Terminada cuando** dos nodos Rust sin puertos abiertos siguen el ledger por iroh con el mismo estado que por TCP, y continúan por TCP al cortar iroh. |

## Metas y cómo van

| Meta | Hoy |
|---|---|
| **Memoria:** un nodo entero en 4 GB; si con Java se demuestra imposible, nunca más del doble | El primer límite no se cumple: el nodo Java por sí solo pasa de 4 GB mientras los clientes leen muchas transacciones. Los picos medidos suman menos que el segundo; la prueba de siete días seguidos es parte de F7 ([cifras](docs/guides/requirements.es.md#memoria)). |
| **Disco:** un nodo de 70 GB; si se demuestra imposible, nunca más de 140 GB | La cumple un nodo de mainnet podado a 30 días; con toda la historia, no ([cifras](docs/guides/requirements.es.md#disco)). |
| **Las mismas respuestas** que el Gateway | 5050 de 5073 peticiones grabadas en mainnet; las otras 23 están [explicadas una a una](docs/phases/F3.es.md#5-diferencias-con-el-gateway). |
| **El abuso** de unos clientes no deja fuera al resto | Cumplida en siete horas de ataques en mainnet ([cifras](docs/phases/F3.es.md#4-mediciones-antes-y-después)). |
| **Sin Gateway** en ninguna billetera ni app | Todavía no: billeteras y apps siguen usando el Gateway. Llega con F6 y F7. |
| **Sin Java** en el nodo | Todavía no: el nodo sigue siendo el de Java. Se sustituye de F9 a F13. |

## Participar

Lo que más ayuda ahora es probar `radixd` en un nodo completo de Stokenet y contar qué falla:
[instalar](docs/guides/install.es.md) · [colaborar](CONTRIBUTING.es.md) ·
[seguridad](SECURITY.es.md).
