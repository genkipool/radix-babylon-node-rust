# Hoja de ruta

[English](ROADMAP.md) · [README](README.es.md) · [Documentación](docs/README.es.md)

Para quien quiera saber qué funciona hoy, qué viene después y cómo se sabe que está terminado.

Estado a 2026-12-29. Las fases van en este orden; no hay fechas. `radixd` todavía no tiene ninguna
versión publicada; el [fork del nodo Java](docs/ARCHITECTURE.es.md#el-fork-del-nodo-java), sí. Lo
previsto puede cambiar al medirlo.

## Adónde va

Hoy una billetera, una dApp o un explorador necesita el Babylon Gateway: un servicio aparte, con una
base de datos PostgreSQL, en una dirección de la que dependen todos. Este proyecto pone dentro del
nodo lo que necesitan, en dos bloques:

- **Bloque A: sin Gateway.** `radixd`, el programa de este proyecto, arranca el nodo Java de Babylon
  y lo vigila. Añade un índice para buscar en el ledger, una API como la del Gateway, la historia en
  ficheros y conexiones con el nodo sin abrir puertos. El índice y la API necesitan el pequeño
  [fork](docs/ARCHITECTURE.es.md#el-fork-del-nodo-java) del nodo que hace este proyecto; con el
  oficial no hay índice ni API: `radixd` lo instala, lo vigila, lo actualiza y hace sus *snapshots*.
- **Bloque B: sin Java.** El nodo Java se sustituye pieza a pieza por Rust, dentro del mismo binario.
  Las órdenes, la configuración y los datos del operador siguen igual.

Al final habrá dos descargas para elegir: con Java y enteramente en Rust.

## Qué funciona hoy

- Instalar, actualizar, vigilar y comprobar un nodo con un solo programa ([F1](docs/phases/F1.es.md)).
- Un índice del ledger: saldos, NFT, metadatos y totales, listos para buscar en ellos y comprobados
  con los hashes del propio ledger ([F2](docs/phases/F2.es.md)).
- Las 36 rutas del Gateway, para leer el ledger y enviar transacciones: una app solo cambia la
  dirección a la que pregunta, la del Gateway por la del nodo ([F3](docs/phases/F3.es.md)). Por ahora,
  la lista de transacciones pasadas llega a unos 30 días atrás; F4 añade las anteriores.
- Abrir esa API a otras máquinas, con límites para que un cliente no deje sin servicio a los demás
  ([guía](docs/guides/open-the-api.es.md)).
- Un servidor MCP (la forma en que un agente de IA usa herramientas), para que un agente consulte el
  nodo y lo maneje.

`radixd` es experimental y no se ha auditado: no lo uses todavía en un validador.

## Las fases de un vistazo

✅ hecha · 🔄 en curso · ⏳ sin empezar

<table>
<tr><th>Fase</th><th>Qué es</th><th>Progreso</th></tr>
<tr><th colspan="3" align="center"><a href="#bloque-a-sin-gateway">Bloque A: sin Gateway</a></th></tr>
<tr><td><a href="docs/phases/F0.es.md">F0</a></td><td><b>Mediciones de partida.</b> Cuánta memoria y disco usa el nodo Java, y qué contesta el Gateway, grabado para comparar después.</td><td align="center">✅</td></tr>
<tr><td><a href="docs/phases/F1.es.md">F1</a></td><td><b>Un programa que lleva el nodo.</b> <code>radixd</code> instala, configura, vigila y actualiza el nodo Java.</td><td align="center">✅</td></tr>
<tr><td><a href="docs/phases/F2.es.md">F2</a></td><td><b>Un índice para buscar en el ledger.</b> Una base de datos dentro de <code>radixd</code> con los saldos, los NFT, los metadatos y los totales de cada token.</td><td align="center">✅</td></tr>
<tr><td><a href="docs/phases/F3.es.md">F3</a></td><td><b>Una API como la del Gateway.</b> Billeteras, dApps y exploradores leen saldos y envían transacciones a través de <code>radixd</code>.</td><td align="center">✅</td></tr>
<tr><td><a href="#f4-toda-la-historia-en-ficheros">F4</a></td><td><b>Toda la historia, en ficheros.</b> Las transacciones antiguas se guardan fuera del nodo, en ficheros que cualquiera puede comprobar y consultar.</td><td align="center">🔄</td></tr>
<tr><td><a href="#f5-nodos-accesibles-sin-puertos-abiertos">F5</a></td><td><b>Nodos accesibles sin puertos abiertos.</b> Una billetera o una app llega a un nodo aunque esté detrás de un router doméstico.</td><td align="center">⏳</td></tr>
<tr><td><a href="#f6-billeteras-y-apps-sin-una-dirección-central">F6</a></td><td><b>Billeteras y apps sin una dirección central.</b> Los programas que usa la gente aprenden a trabajar con varios nodos.</td><td align="center">⏳</td></tr>
<tr><td><a href="#bloque-a-sin-gateway">F7</a></td><td><b>Nadie necesita el Gateway.</b> Billeteras y apps funcionan 30 días sin llamarlo, y el nodo gasta menos memoria y disco.</td><td align="center">⏳</td></tr>
<tr><th colspan="3" align="center"><a href="#bloque-b-el-nodo-en-rust">Bloque B: el nodo en Rust</a></th></tr>
<tr><td><a href="#bloque-b-el-nodo-en-rust">F8</a></td><td><b>Un banco de pruebas para comparar.</b> Los mismos escenarios y los mismos fallos, contra el nodo Java y contra el código en Rust.</td><td align="center">⏳</td></tr>
<tr><td><a href="#bloque-b-el-nodo-en-rust">F9</a></td><td><b>Las primeras piezas en Rust.</b> Las que no hablan con otros nodos, como las reglas que impiden a un validador votar dos veces.</td><td align="center">⏳</td></tr>
<tr><td><a href="#bloque-b-el-nodo-en-rust">F10</a></td><td><b>Sincronizar el ledger con Rust.</b> Pedir a otros nodos las transacciones que faltan, hasta estar al día.</td><td align="center">⏳</td></tr>
<tr><td><a href="#bloque-b-el-nodo-en-rust">F11</a></td><td><b>Hablar con otros nodos desde Rust.</b> Las conexiones y los mensajes de la red de Radix, iguales byte a byte.</td><td align="center">⏳</td></tr>
<tr><td><a href="#bloque-b-el-nodo-en-rust">F12</a></td><td><b>El consenso en Rust.</b> El acuerdo entre validadores, por votos, sobre qué transacciones se confirman y en qué orden.</td><td align="center">⏳</td></tr>
<tr><td><a href="#bloque-b-el-nodo-en-rust">F13</a></td><td><b>Un nodo sin Java.</b> El nodo entero en un solo programa en Rust, que gasta menos memoria.</td><td align="center">⏳</td></tr>
<tr><td><a href="#bloque-b-el-nodo-en-rust">F14</a></td><td><b>Otra forma de conectar los nodos.</b> Los nodos Rust hablarán entre sí también por iroh, la conexión cifrada de F5, sin abrir puertos.</td><td align="center">⏳</td></tr>
</table>

Qué se construyó de F0 a F3, cómo se probó y sus límites están en sus páginas. Qué cambia al
actualizar `radixd`, en el [registro de cambios](CHANGELOG.es.md).

## Bloque A: sin Gateway

Fases F0 a F7. Al acabarlas, ninguna billetera ni app necesita el Gateway. De F4 a F6 hay más detalle
debajo de la tabla.

| Fase | Qué se hace | Pro&shy;greso |
|---|---|:---:|
| **[F0](docs/phases/F0.es.md)**<br>Mediciones de partida | Se mide cuánta memoria, disco y tiempo usa el nodo Java, y se graban peticiones reales al Gateway con sus respuestas, en mainnet (la red real) y en Stokenet (la red de pruebas de Radix).<br>**Antes:** nadie puede demostrar si un cambio mejora o empeora.<br>**Después:** cada cambio se compara con cifras y respuestas reales. | ✅ |
| **[F1](docs/phases/F1.es.md)**<br>Un programa que lleva el nodo | Se crea `radixd`: un programa y un fichero de configuración. Descarga y comprueba el nodo Java, lo configura, lo arranca, vigila su salud y lo reinicia si falla. También lo actualiza, crea y comprueba copias del ledger (*snapshots*) y se hace cargo de un nodo que ya existe sin perder sus claves ni sus datos.<br>**Antes:** el nodo Java se instala, se vigila y se actualiza con herramientas aparte.<br>**Después:** lo hace un solo programa, que vuelve a la versión anterior si una actualización falla. | ✅ |
| **[F2](docs/phases/F2.es.md)**<br>Un índice para buscar en el ledger | `radixd` lee del nodo cada transacción confirmada, la comprueba y apunta lo que cambia en una base de datos propia, el índice: saldos, NFT, metadatos y cuánto hay de cada token. Un nodo que ya funciona, con el fork de este proyecto, llena el índice con su estado actual, sin repetir toda la historia.<br>**Antes:** saber todo lo que tiene una cuenta exige el Gateway y su PostgreSQL.<br>**Después:** lo sabe `radixd`, en la misma máquina que el nodo. | ✅ |
| **[F3](docs/phases/F3.es.md)**<br>Una API como la del Gateway | `radixd` contesta a las 36 rutas del Gateway con el mismo formato: leer cuentas y tokens, simular una transacción, enviarla y seguirla hasta que se confirma. Sus respuestas se comparan con las grabadas en F0. El operador puede abrir esta API a otras máquinas, con límites para que un cliente no deje sin servicio a los demás.<br>**Antes:** el índice existe, pero las apps no saben preguntarle.<br>**Después:** una app lo usa cambiando solo la URL. | ✅ |
| **[F4](#f4-toda-la-historia-en-ficheros)**<br>Toda la historia, en ficheros | Se copia toda la historia del ledger a ficheros que llevan las firmas de los validadores, y a tablas en las que se puede buscar. Los ficheros se suben solos a donde elija el operador, y `radixd` contesta con ellos lo que el nodo ya ha borrado. También llegan una instalación guiada, un menú en la terminal, abrir o cerrar la API en un paso y la documentación de la API.<br>**Antes:** un nodo no puede dar la historia que borró para ahorrar disco.<br>**Después:** contesta con la historia de los ficheros, y sigue ahorrando disco. | 🔄 |
| **[F5](#f5-nodos-accesibles-sin-puertos-abiertos)**<br>Nodos accesibles sin puertos abiertos | Billeteras y apps se conectan al nodo con iroh, una conexión cifrada que atraviesa los routers domésticos. Se construye la forma de encontrar nodos y de cambiar a otro cuando uno falla, y los nodos se reparten la historia. El operador aprueba las acciones peligrosas desde su billetera, y un validador puede tener un segundo servidor que toma el relevo si falla el primero.<br>**Antes:** para usar un nodo desde fuera hay que abrir puertos y tener un dominio y un certificado.<br>**Después:** no hace falta nada de eso, y se encuentra otro nodo cuando uno falla. | ⏳ |
| **[F6](#f6-billeteras-y-apps-sin-una-dirección-central)**<br>Billeteras y apps sin una dirección central | Se cambian los programas que usa la gente para que trabajen con varios nodos: las billeteras de Android e iOS, el conector del navegador, las herramientas para hacer dApps y la web `radix-community`. Los cambios se ofrecen a quienes mantienen cada programa.<br>**Antes:** todos dependen de la dirección del Gateway: si falla, dejan de funcionar.<br>**Después:** cada uno tiene una lista de nodos y cambia de uno a otro automáticamente. | ⏳ |
| **F7**<br>Nadie necesita el Gateway | El nodo aprende a contestar por sí mismo las lecturas más comunes, como el estado actual de una cuenta, así que el índice pasa a ser opcional. Los validadores dejan de guardar datos que solo necesita una API. Para no pasar de la meta de disco, un nodo podado, el que guarda solo la historia reciente, sigue borrando la antigua automáticamente, y nunca antes de comprobar que hay dos copias de ella.<br>**Antes:** billeteras y apps aún pueden acudir al Gateway para lo que un nodo no les dé.<br>**Después:** ninguna billetera ni app lo necesita.<br>**Terminada cuando** las billeteras y apps de F6 funcionan 30 días sin una sola llamada al Gateway, y un nodo de mainnet pasa siete días dentro de la memoria y el disco de [las metas](#metas-y-cómo-van). | ⏳ |

### F4: toda la historia, en ficheros

Un nodo puede borrar historia antigua para ahorrar disco. Con esta fase, esa historia se guarda antes
en ficheros que cualquiera puede comprobar y consultar.

- **Exportación** del ledger en segmentos con las firmas de los validadores. Dos nodos escriben el
  mismo segmento, byte a byte, así cualquiera puede comparar las copias de dos operadores.
- **Tablas de transacciones, eventos, saldos, metadatos y validadores**, en Parquet, un formato que
  leen las herramientas de datos habituales, con índices para buscar por cuenta o por recurso.
- **Las firmas de los validadores, comprobadas** antes de que una transacción entre en el índice. Hoy
  solo se comprueban los hashes del ledger, que demuestran que los datos cuadran entre sí, pero no que
  los validadores los aprobaran.
- **Subida automática** a una carpeta, un servidor web, S3, archive.org o Hugging Face.
- **Ningún nodo borra historia sin comprobar antes que hay dos copias de ella**, en sitios distintos.
  Pueden ser copias suyas o de otros operadores, así que un nodo podado, el que guarda solo la
  historia reciente, no tiene que exportarla él.
- **Preguntas sobre historia antigua, contestadas con esos ficheros** cuando el nodo ya no la guarda:
  por ejemplo, el tiempo activo de un validador desde el principio.
- **Un menú en la terminal**, para manejar el nodo sin saberse las órdenes: se abre al ejecutar
  `radix-cli`, la orden con la que se administra `radixd`, sin nada detrás. También una página de
  manual y más órdenes disponibles para los agentes de IA.
- **La API, abierta a otras máquinas o cerrada en un paso**, sin reiniciar el nodo.
- **Instalación guiada con una sola orden:** un asistente hace unas pocas preguntas y deja el nodo en
  marcha. Sirve en una máquina Linux; en Docker, donde escribe el `docker-compose.yml` y arranca el
  contenedor; y en LXD, Incus o Proxmox, programas que reparten una máquina en varias, donde crea un
  contenedor LXC e instala el nodo dentro.
- **Documentación de la API** para quien haga una app.

**Terminada cuando** la historia de Stokenet y una parte de la de mainnet están publicadas en este
formato, una API contesta con ellas y la lista de validadores de una web real funciona con un nodo que
solo guarda historia reciente.

### F5: nodos accesibles sin puertos abiertos

Las conexiones usan [iroh](https://www.iroh.computer): cifradas, directas entre dos máquinas aunque
estén detrás de un router doméstico, y, cuando no hay otro camino, por un relé: un servidor intermedio
que pasa los datos cifrados.

- **Leer un nodo desde cualquier sitio**, sin certificado, dominio ni puertos abiertos.
- **Encontrar nodos automáticamente**, y pasar a otro cuando uno falla.
- **Historia repartida entre nodos**, en vez de descargada de un servidor.
- **Un nodo nuevo arranca podado**: guarda solo unos 30 días de historia, aunque el disco sea grande.
  Quien quiera toda la historia lo elige al instalar. El nodo recibe de otros nodos, y no de un solo
  servidor, una copia del ledger ya podada, sin necesitar el doble de disco. Comprueba que los datos de
  la copia son los que firmaron los validadores, y pide a la red solo las transacciones posteriores. Si
  nadie ofrece una copia, sincroniza desde el principio y borra la historia antigua mientras avanza,
  aquí también solo después de comprobar que hay dos copias de ella. Falta medir si así cabe en el disco de [un
  nodo podado](docs/guides/requirements.es.md#qué-máquina-elegir). Los validadores arrancarán podados
  solo cuando una prueba demuestre que borrar historia no les hace perder propuestas de bloques.
- **Cada nodo completo ofrece a los demás una copia podada de su ledger**, por iroh y sin depender
  de otros servicios. Por defecto, el nodo guarda esa copia y la ofrece, si le sobra disco y con
  límites para que las descargas no frenen al nodo. El operador puede hacer que el nodo deje de
  ofrecer la copia. El operador también puede hacer que la copia se suba automáticamente a otro
  sitio, como un servidor web o S3: el nodo anuncia esa dirección y los demás descargan la copia de
  allí. Un validador nunca ofrece copias, para dedicarse solo al consenso.
- **Nodos que se conectan entre sí sin abrir puertos.** Falta demostrar que esas conexiones funcionan bien;
  si no, los nodos seguirán conectándose por TCP, como hoy.
- **Relés de los propios operadores**, para no depender de servidores ajenos. La billetera también
  puede usarlos para conectar con las dApps.
- **Acciones peligrosas**, como cambiar claves o abrir la API, **aprobadas en la Radix Wallet del
  operador**, también cuando las pide un agente de IA desde otro equipo.
- **Crear el validador desde la Radix Wallet, con un código QR.** Al instalar un validador, solo o
  junto a un nodo completo, `radixd` espera a que el nodo esté al día y mira si ese validador ya existe
  en la red. Si no existe, ofrece crearlo. Pide la comisión, el nombre, la descripción, los enlaces y si
  acepta que otras personas deleguen en él, y no pasa a la pregunta siguiente hasta que la respuesta es
  válida. Después enseña un código QR para conectar la billetera y le manda la transacción, que el
  operador revisa y firma. Crear el validador no lo pone a validar: activarlo es un paso aparte. También
  se puede crear más tarde, desde el menú de la terminal.
- **Dos servidores para un validador:** si falla el primero, el segundo toma el relevo automáticamente,
  y nunca firman los dos a la vez.
- **Límites para la Core API**, la API interna del nodo Java que lee `radixd`, para poder abrirla a la
  red local sin que un cliente sature el nodo. Hoy no tiene ninguno.
- **Apps que esperan transacciones nuevas** en vez de preguntar una y otra vez: el nodo contesta
  cuando hay alguna. Solo se quedará si al medirlo resulta mejor.

**Terminada cuando** una billetera de prueba y una app leen de un nodo detrás de un router sin nada abierto, y
siguen con otro nodo cuando ese nodo se apaga; y una billetera firma en una dApp solo con el relé de
un operador, y sigue con otro relé cuando ese relé se apaga.

### F6: billeteras y apps sin una dirección central

Aquí el trabajo está en los programas que usa la gente: las billeteras de Android e iOS, el conector
del navegador, el dApp toolkit, la comprobación del inicio de sesión (ROLA), el SDK de Rust y la web
`radix-community`. La meta es que cada uno tenga una lista de nodos, encuentre otros y cambie de uno a
otro automáticamente.

La mayoría de estos programas no son de este proyecto: los cambios se ofrecerán a quienes los
mantienen. Si no los aceptan, habrá versiones aparte, marcadas como no oficiales.

**Terminada cuando** saldos, NFT, staking, historial, envíos e inicio de sesión funcionan en Stokenet
y en mainnet con el Gateway bloqueado, y siguen al apagar el nodo en uso.

## Bloque B: el nodo en Rust

Se busca gastar menos memoria y tener un solo programa que cuidar en vez de dos. El protocolo no
cambia.

Un fallo en el consenso puede parar un nodo o separarlo de la red. Por eso cada pieza se compara
primero con el nodo Java, y un nodo completo va siempre antes que un validador. Un nodo completo solo
sigue el ledger y no vota, así que puede funcionar pronto en mainnet; un validador vota primero en una
red privada, y solo después en Stokenet. No está previsto votar en mainnet: allí el
nodo en Rust se piensa como nodo completo que da servicio a billeteras y apps, y el validador se
prueba en Stokenet. Para los validadores de mainnet está la descarga con Java, que sigue disponible.

Fases F8 a F14:

| Fase | Qué se hace | Pro&shy;greso |
|---|---|:---:|
| **F8**<br>Un banco de pruebas para comparar | Se construye un simulador de red que repite siempre los mismos fallos, se graban mensajes de nodos Java reales y se prepara el nodo para que el código en Rust haga los mismos cálculos a la vez que Java, solo para comparar: el nodo sigue usando el resultado de Java.<br>**Antes:** no se puede demostrar que el código en Rust hace lo mismo que Java.<br>**Después:** cada diferencia se ve antes de llegar a una red real.<br>**Terminada cuando** los mismos escenarios se ejecutan contra el nodo Java y contra el código en Rust. | ⏳ |
| **F9**<br>Las primeras piezas en Rust | Se escriben en Rust cuatro partes del nodo que no hablan con otros nodos: dónde se guardan los bloques propuestos, las reglas que impiden votar dos veces, la elección de qué transacciones pendientes se reenvían y la configuración. El nodo Java las usa, y cada una se compara con la versión en Java de esa misma parte. Si las reglas de voto en Rust fallan una comprobación, el nodo deja de votar, para no votar nunca dos veces.<br>**Antes:** esas partes solo existen en Java.<br>**Después:** el nodo Java funciona con las de Rust, que dan el mismo resultado.<br>**Terminada cuando** cada una da lo mismo que su versión en Java. | ⏳ |
| **F10**<br>Sincronizar el ledger con Rust | Se escribe en Rust la parte que pide a otros nodos las transacciones que faltan y las comprueba, hasta que el nodo está al día. Se prueba con Stokenet entera y se compara la velocidad con la de Java.<br>**Antes:** Java pide las transacciones que faltan.<br>**Después:** lo hace Rust, desde un snapshot (podado por defecto, como en F5) o desde cero.<br>**Terminada cuando** un nodo sincroniza Stokenet desde cero y desde un snapshot, con su velocidad comparada con la de Java. | ⏳ |
| **F11**<br>Hablar con otros nodos desde Rust | Se escribe en Rust cómo encuentra un nodo a los demás, cómo abre con ellos una conexión cifrada y cómo escribe y lee sus mensajes, iguales byte a byte a los de Java. Se prueba con nodos Java reales y con mensajes mal formados.<br>**Antes:** solo Java sabe hablar con los demás nodos.<br>**Después:** Rust también, y los nodos Java no notan la diferencia.<br>**Terminada cuando** el código en Rust escribe los mismos mensajes que se grabaron en F8, habla con nodos Java reales y aguanta mensajes mal formados. | ⏳ |
| **F12**<br>El consenso en Rust | Se escribe en Rust el consenso: cómo los validadores acuerdan, por votos, qué transacciones se confirman y en qué orden. Primero solo calcula los votos y se comparan con los de Java durante semanas; después sigue mainnet sin votar; después vota en una red privada y en Stokenet.<br>**Antes:** solo Java calcula y firma los votos.<br>**Después:** Rust sigue mainnet sin votar, y vota en una red privada y en Stokenet.<br>**Terminada cuando** el estado del ledger es el mismo que con Java después de cada transacción. | ⏳ |
| **F13**<br>Un nodo sin Java | Cuando pasan 30 días seguidos sin que ningún trabajo llegue a Java, en Stokenet y en mainnet, se quita Java y queda un solo programa. Se ajusta la memoria y se prueba siete días seguidos en Stokenet y en mainnet. La descarga con Java sigue disponible.<br>**Antes:** hay dos programas en marcha, Java y Rust.<br>**Después:** hay uno, y un nodo completo con su índice cabe en 4 GB de memoria.<br>**Terminada cuando** un nodo completo con su índice, ya sin Java, pasa esos siete días en 4 GB. | ⏳ |
| **F14**<br>Otra forma de conectar los nodos | Los nodos Rust podrán usar también entre ellos iroh, la conexión cifrada de F5. Si el otro nodo no la conoce, siguen con la conexión TCP de hoy.<br>**Antes:** los nodos solo hablan TCP. Si la prueba de F5 sale bien, iroh lleva esas conexiones TCP de un nodo a otro sin abrir puertos, pero los nodos siguen hablando TCP.<br>**Después:** los nodos Rust hablan iroh directamente, sin abrir puertos, y TCP se mantiene siempre como alternativa.<br>**Terminada cuando** dos nodos Rust sin puertos abiertos siguen el ledger por iroh con el mismo estado que por TCP, y al cortar iroh continúan por TCP, conectándose a otros nodos que sí tienen el puerto abierto. | ⏳ |

## Metas y cómo van

| Meta | Hoy |
|---|---|
| **Memoria:** un nodo entero en 4 GB; si con Java se demuestra imposible, nunca más de 8 GB | Los 4 GB no se cumplen: el nodo Java por sí solo los pasa mientras los clientes leen muchas transacciones. Los picos medidos del nodo Java y de `radixd` suman menos de 8 GB; la prueba de siete días seguidos es parte de F7 ([cifras](docs/guides/requirements.es.md#memoria)). |
| **Disco:** un nodo de 70 GB; si se demuestra imposible, nunca más de 140 GB | La cumple un nodo de mainnet que guarda solo los últimos 30 días de historia; con toda la historia, no ([cifras](docs/guides/requirements.es.md#disco)). |
| **Las mismas respuestas** que el Gateway | 5050 de 5073 peticiones grabadas en mainnet; las otras 23 están [explicadas una a una](docs/phases/F3.es.md#5-diferencias-con-el-gateway). |
| **El abuso** de unos clientes no deja fuera al resto | Cumplida en siete horas de ataques en mainnet ([cifras](docs/phases/F3.es.md#4-mediciones-antes-y-después)). |
| **Sin Gateway** en ninguna billetera ni app | Todavía no: billeteras y apps siguen usando el Gateway. Dejan de necesitarlo con F6 y F7. |
| **Sin Java** en el nodo | Todavía no: el nodo sigue siendo el de Java. Se sustituye de F9 a F13. |

## Participar

Lo que más ayuda ahora es probar `radixd` en un nodo completo de Stokenet y contar qué falla:
[instalar](docs/guides/install.es.md) · [colaborar](CONTRIBUTING.es.md) · [seguridad](SECURITY.es.md).
